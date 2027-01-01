//! Remote page preview: `createRemoteStoryRpc` of packages/core-ui/settings-modal.stories.tsx (deleted 2026-10-01) as a
//! scripted gxserver (Easy Connect running with a pairing code and two paired devices, Tailscale
//! detected, SSH access on), answering from in-memory state so toggles, Turn on SSH access and
//! Remove behave like the real daemon.
//!
//! States: `remote` (the Remote story), `remote-easy-connect` (Easy Connect expanded),
//! `remote-computer` (its Connect a computer tab), `remote-qr` (the Show QR dialog),
//! `remote-paired-confirm` (a paired device's Remove confirmation), `remote-ssh-off`
//! (RemoteSshAccessOff, Easy Connect expanded), `remote-ssh-link` (SSH off on the Tailscale page,
//! its "turn it on" link just followed), `remote-ssh-popover` (SSH off with the Windows
//! instructions open), `remote-ec-off` (RemoteEasyConnectOff, expanded), `remote-ec-off-waiting` (Easy Connect
//! off, nothing paired yet, a phone that signs in over SSH waiting with its PIN),
//! `remote-tailscale`,
//! `remote-tailscale-manual` (Tailscale expanded, typed values shown), `remote-tailscale-qr`
//! (Tailscale's code in the Show QR dialog), `remote-machines` (the Remote machines tab),
//! `remote-add-machine`,
//! `remote-add-ec` (Add a machine in Easy Connect code mode with a code pasted),
//! `remote-edit-machine` (the saved machine's dialog through `initialRemoteMachineId`),
//! `remote-edit-machine-advanced` (the same dialog with its Advanced section open),
//! `remote-advanced` (Advanced open with the raw JSON), `remote-no-server` (no gxserver
//! connection), and the deep links `remote-deeplink-ec` / `remote-deeplink-tailscale`
//! (`initialRemoteSection`: the card opens and scrolls to the top), `remote-machine-failed` (the
//! Remote machines tab with Macbook's setup failed: its tile's short status) and
//! `remote-machine-failed-sheet` (Macbook's sheet with the status panel, Reinstall included),
//! `remote-screen` (the Remote screen row open with it on, Phone microphone ready, shared with a
//! phone, two always allowed devices and ready Mac permissions), `remote-screen-off` (the same row
//! with the switch off), `remote-screen-mic-install` / `remote-screen-mic-ready`
//! / `remote-screen-mic-update` / `remote-screen-mic-reinstall` / `remote-screen-mic-linux` /
//! `remote-screen-mic-windows` (each virtual microphone driver state in one command),
//! `remote-screen-part-waiting` / `-downloading` / `-installing` / `-failed` / `-failed-off` (the part that shares
//! the screen, still to come),
//! and `remote-screen-machine` (the connected machine's dialog with Open screen),
//! `remote-screen-mac` / `remote-screen-mac-control` (a Mac where GhostexScreen has neither
//! permission / only Screen Recording) and `remote-screen-machine-permission` (the dialog of a Mac
//! that still needs Accessibility). `GHOSTEX_NATIVE_MODAL_DEMO_PAGE=<page id>` draws any of them on one
//! Devices page and `GHOSTEX_NATIVE_MODAL_DEMO_QUERY=<words>` as a search finds it. The page reads the other
//! states from `preview_state` (settings_modal/tabs/remote/mod.rs `apply_preview_state`).
//! Each state opens the page that has it (`page_of`): the lists, the windows and the switch of
//! this computer's screen on Your devices, Easy Connect, Tailscale, SSH and the Power User Flags on
//! Ways to connect, and a shared screen's settings on Remote screen. `remote-this-computer` opens
//! this computer's window. The app draws the map and the computers itself (device_checks.rs), so
//! here Your devices shows the saved computers as the browser does.
use ghostex_gx_protocol::pairing::is_phone_platform;
use serde_json::{Map, Value, json};
use std::cell::RefCell;

/// As long as a real Easy Connect address (172 bytes), so the Show QR preview is as dense as the
/// real code.
const ADDRESS: &str = "tcCjsq-3AB0hMagbmM9h7BLDAnj5wE4r7J-GfQ7BY0Tk-XkgVPxurlosA0Q1MX5x1LMD_ze_MWOxAtD_DVHvaHQ02FrOjx2wehzxwWWl0q0SBLVltguGmo1ObLVcDn91WRdN6ySQrRbP6-FY6Zx9S9t0IOIE9_Ymn50_C_xS921ROogm68ULqLhRgkPKAAW2oI5z5fmlk8cxUcm98yKgyY2pIg8Z1zvLGFtkZmjg";

struct RemoteFixture {
    easy_connect: Value,
    access: Value,
    devices: Vec<Value>,
    /// Phones waiting for approval (`/api/pairedDevices`'s `pending`).
    pending: Vec<Value>,
    /// `/api/remoteScreenStatus` (tabs/remote/remote_screen.rs).
    screen: Value,
    /// `/api/remoteScreenMicStatus` (tabs/remote/remote_screen_mic.rs).
    mic_status: Value,
    /// `/api/outsideApps` (tabs/remote/outside_apps.rs).
    apps: Value,
}

thread_local! {
    static FIXTURE: RefCell<Option<RemoteFixture>> = const { RefCell::new(None) };
    /// The story state, for the app answers that differ by state (a failing machine).
    static STATE: RefCell<String> = const { RefCell::new(String::new()) };
}

fn failed_machine_state() -> bool {
    STATE.with(|state| state.borrow().starts_with("remote-machine-failed"))
}

fn iso_now_minus_hours(hours: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
        - hours * 3600;
    let days = now.div_euclid(86_400);
    let seconds = now.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

/// `GHOSTEX_NATIVE_MODAL_DEMO_RELAY=ghostex|public|custom`: the Easy Connect Relay choice the
/// preview shows (none set: the page's fallback, public relays only).
fn demo_relay() -> Value {
    match std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_RELAY").as_deref() {
        Ok("ghostex") => {
            json!({ "mode": "ghostex", "customHost": "", "host": "relay-eu.ghostex.dev", "running": true, "token": ADDRESS, "reachable": true, "lastError": null })
        }
        Ok("custom") => {
            json!({ "mode": "custom", "customHost": "relay.example.com", "host": "relay.example.com", "running": true, "token": ADDRESS, "reachable": true, "lastError": null })
        }
        Ok("public") => {
            json!({ "mode": "public", "customHost": "", "host": null, "running": false, "token": null, "reachable": null, "lastError": null })
        }
        _ => Value::Null,
    }
}

fn mic_status_with(overrides: &[(&str, Value)]) -> Value {
    let mut base = json!({
        "platform": "macos",
        "backend": "ghostex-driver",
        "ready": true,
        "deviceName": "Ghostex Microphone",
        "driverInstalled": true,
        "driverLoaded": true,
        "driverBundled": true,
        "installedVersion": "1.0.0",
        "bundledVersion": "1.0.0",
        "updateAvailable": false,
        "fallbackDevice": null,
        "pipewireFifo": null,
        "installHint": null,
        "setupUrl": null,
    });
    if let Some(obj) = base.as_object_mut() {
        for (k, v) in overrides {
            obj.insert((*k).to_string(), v.clone());
        }
    }
    base
}

fn mic_status_for(state: &str) -> Value {
    let env_mode = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_MIC").ok();
    let mode = state
        .strip_prefix("remote-screen-mic-")
        .or(env_mode.as_deref())
        .unwrap_or("ready");
    match mode {
        "install" => mic_status_with(&[
            ("ready", json!(false)),
            ("deviceName", Value::Null),
            ("driverInstalled", json!(false)),
            ("driverLoaded", json!(false)),
            ("installedVersion", Value::Null),
            (
                "installHint",
                json!(
                    "macOS needs a small sound driver for this. It asks for your password and stops sound for a moment."
                ),
            ),
        ]),
        "reload" | "reinstall" => mic_status_with(&[
            ("ready", json!(false)),
            ("deviceName", Value::Null),
            ("driverLoaded", json!(false)),
        ]),
        "update" => mic_status_with(&[
            ("bundledVersion", json!("1.1.0")),
            ("updateAvailable", json!(true)),
        ]),
        "linux" => mic_status_with(&[
            ("platform", json!("linux")),
            ("backend", json!("pipewire")),
            ("driverInstalled", json!(false)),
            ("driverBundled", json!(false)),
            ("installedVersion", Value::Null),
            ("bundledVersion", Value::Null),
        ]),
        "windows" => mic_status_with(&[
            ("platform", json!("windows")),
            ("backend", json!("none")),
            ("ready", json!(false)),
            ("deviceName", Value::Null),
            ("driverInstalled", json!(false)),
            ("driverLoaded", json!(false)),
            ("driverBundled", json!(false)),
            ("installedVersion", Value::Null),
            ("bundledVersion", Value::Null),
            (
                "installHint",
                json!("Windows needs a virtual microphone, such as VB-CABLE."),
            ),
            ("setupUrl", json!("https://vb-audio.com/Cable/")),
        ]),
        _ => mic_status_with(&[]),
    }
}

fn fixture_for(state: &str) -> RemoteFixture {
    let easy_connect_enabled = !matches!(state, "remote-ec-off" | "remote-ec-off-waiting");
    let waiting = state == "remote-ec-off-waiting";
    let ssh_enabled = !matches!(
        state,
        "remote-ssh-off" | "remote-ssh-popover" | "remote-ssh-link"
    );
    let mic_status = mic_status_for(state);
    let mic_on = state == "remote-screen" || state.starts_with("remote-screen-mic-");
    let platform = match state {
        "remote-screen-mic-linux" => "linux-wayland-portal",
        "remote-screen-mic-windows" => "windows",
        s if s == "remote-screen"
            || s == "remote-screen-mac"
            || s.starts_with("remote-screen-mac-")
            || s.starts_with("remote-screen-mic-") =>
        {
            "macos"
        }
        _ => "linux-wayland-portal",
    };
    let permissions = match state {
        "remote-screen-mac" => json!({ "screenRecording": false, "accessibility": false }),
        "remote-screen-mac-control" => {
            json!({ "screenRecording": true, "accessibility": false })
        }
        _ if platform == "macos" => json!({ "screenRecording": true, "accessibility": true }),
        _ => Value::Null,
    };
    let part = state
        .strip_prefix("remote-screen-part-")
        .map(|phase| phase.trim_end_matches("-off"));
    let helper_download = part.map(|phase| match phase {
        "downloading" => json!({ "phase": phase, "percent": 42, "sizeBytes": 4_504_860 }),
        "failed" => json!({ "phase": phase, "reason": "offline" }),
        _ => json!({ "phase": phase }),
    });
    RemoteFixture {
        apps: outside_apps(state),
        screen: json!({
            "enabled": !is_screen_off(state),
            "helperInstalled": part.is_none(),
            "helperDownload": helper_download,
            "running": state == "remote-screen",
            "locked": false,
            "viewerDeviceId": "dev-1",
            "viewerName": "Pixel 9 Pro",
            "viewerCount": if state == "remote-screen" { 1 } else { 0 },
            "platform": platform,
            "permissions": permissions,
            "portalTokenSaved": true,
            "fileTransferEnabled": true,
            "soundEnabled": true,
            "clipboardEnabled": state == "remote-screen",
            "micEnabled": mic_on,
            "micMuted": false,
            "micDriver": mic_status.clone(),
            "lockOnEndEnabled": false,
            "notificationTargetMode": "windowOnly",
            "agentAccessEnabled": false,
            "approvedDevices": [
                { "deviceId": "dev-1", "deviceName": "Pixel 9 Pro", "approvedAtMs": 0 },
                { "deviceId": "dev-2", "deviceName": "Studio", "approvedAtMs": 0 },
            ],
            "pendingApprovals": [],
        }),
        mic_status,
        easy_connect: json!({
            "allowedClientKeys": [],
            "binaryFound": true,
            "binaryPath": "/Applications/Ghostex.app/Contents/Resources/bin/tailcat",
            "binaryVersion": "0.4.2",
            "enabled": easy_connect_enabled,
            "lastError": null,
            "ports": [22, 58744],
            "running": easy_connect_enabled,
            "token": if easy_connect_enabled { json!(ADDRESS) } else { Value::Null },
            "relay": demo_relay(),
        }),
        access: json!({
            "computerName": "Mohamad's Laptop",
            "platform": "macos",
            "ssh": { "checkedAt": iso_now_minus_hours(0), "detail": null, "enabled": ssh_enabled, "port": 22 },
            "tailscale": {
                "account": "madda@github",
                "installed": true,
                "ip": "100.77.81.4",
                "magicDnsName": "laptop.tail1a2b.ts.net",
                "running": true,
                "sshEnabled": false,
            },
            "username": "madda",
        }),
        pending: if waiting {
            vec![json!({
                "id": "pd_story",
                "name": "Gregg's iPhone",
                "platform": "ios",
                "pin": "T8R3YE",
                "words": ["teapot", "rabbit", "sparrow"],
                "approvalId": "apr_story",
                "requestedAtMs": 0,
                "expiresAtMs": 0,
                "overSsh": true,
            })]
        } else {
            Vec::new()
        },
        devices: if waiting {
            Vec::new()
        } else {
            vec![
                json!({
                    "id": "dev-1",
                    "lastSeenAt": iso_now_minus_hours(0),
                    "name": "Pixel 9 Pro",
                    "pairedAt": iso_now_minus_hours(0),
                    "platform": "android",
                    "sshKeyFingerprint": "SHA256:aaaa",
                }),
                json!({
                    "id": "dev-2",
                    "lastSeenAt": iso_now_minus_hours(26),
                    "name": "Studio",
                    "pairedAt": "2026-09-01T10:00:00.000Z",
                    "platform": "macos",
                    "sshKeyFingerprint": "SHA256:bbbb",
                }),
            ]
        },
    }
}

/// The apps that may use Ghostex: `remote-apps`, `-none`, `-off`, `-lost`, `-own`, `-change`,
/// `-remove`, `-visitors`.
fn outside_apps(state: &str) -> Value {
    let now = chrono::Utc::now().timestamp_millis();
    if state.starts_with("remote-apps-wizard-") {
        return json!({ "on": false, "way": "tunnel", "apps": [], "visitors": [], "projects": [] });
    }
    let apps = json!([
        { "id": "claude", "name": "Claude", "kind": "claude", "level": "send", "projects": ["shop", "docs"], "computers": [{ "id": "S2", "name": "Mini", "projects": ["api"] }], "enabled": true, "signedIn": true, "lastUsedAtMs": now - 120_000 },
        { "id": "grok", "name": "Grok Bot", "kind": "grok-bot", "level": "look", "projects": "all", "enabled": true, "signedIn": true, "lastUsedAtMs": now - 7_200_000 },
        { "id": "own", "name": "Home assistant", "kind": "other", "level": "start", "projects": ["shop"], "enabled": false, "signedIn": false, "lastUsedAtMs": null },
    ]);
    json!({
        "on": state != "remote-apps-off" && state != "remote-apps-none",
        "way": if state == "remote-apps-own" { "own" } else { "tunnel" },
        "ownAddress": "https://studio.example.ts.net",
        "funnelOff": (state == "remote-apps-own").then_some("tailscale funnel --https=443 off"),
        "addressLost": state == "remote-apps-lost",
        "apps": if state == "remote-apps-none" { json!([]) } else { apps },
        "fromNewer": [],
        // Also the answer to "computers".
        "computers": [
            { "id": "S2", "name": "Mini", "projects": [
                { "id": "api", "name": "Shop API" },
                { "id": "notes", "name": "Notes" },
            ] },
        ],
        "visitors": if state == "remote-apps-visitors" {
            json!([{ "computerId": "S3", "computer": "Studio", "appId": "poke", "name": "Poke", "kind": "poke", "level": "look", "stopped": false, "lastUsedAtMs": now - 300_000 }])
        } else {
            json!([])
        },
        "projects": [
            { "id": "shop", "name": "Shop" },
            { "id": "docs", "name": "Docs" },
            { "id": "site", "name": "Website" },
        ],
    })
}

fn is_remote_state(state: &str) -> bool {
    state == "remote" || state.starts_with("remote-")
}

fn is_screen_off(state: &str) -> bool {
    matches!(state, "remote-screen-off" | "remote-screen-part-failed-off")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    if !is_remote_state(state) {
        return;
    }
    FIXTURE.with(|fixture| *fixture.borrow_mut() = Some(fixture_for(state)));
    STATE.with(|stored| *stored.borrow_mut() = state.to_string());
    if state.starts_with("remote-screen") {
        settings.insert("remoteScreenEnabled".into(), json!(!is_screen_off(state)));
        if state == "remote-screen" || state.starts_with("remote-screen-mic-") {
            settings.insert("remoteScreenMic".into(), json!(true));
        }
    }
    if state.starts_with("remote-machine-failed") {
        settings.insert(
            "remoteMachines".into(),
            json!([
                { "id": "story-windows", "name": "Windows", "sshHost": "100.105.82.19", "sshPasswordSaved": true, "sshUser": "madda" },
                { "id": "story-macbook", "name": "Macbook", "shortName": "MC", "sshHost": "100.77.81.4", "sshPasswordSaved": true, "sshUser": "madda" },
                { "id": "story-repro", "name": "SSH repro test 2", "shortName": "R2", "sshHost": "localhost", "sshUser": "madda" },
                { "id": "story-kubuntu", "name": "Kubuntu VM", "sshHost": "172.22.23.53", "sshUser": "madda", "disabled": true }
            ]),
        );
        return;
    }
    let omit_remote_machines = matches!(
        state,
        "remote-ssh-off"
            | "remote-ssh-popover"
            | "remote-ec-off"
            | "remote-ec-off-waiting"
            | "remote-empty"
    ) || (state.starts_with("remote-screen")
        && !state.starts_with("remote-screen-machine"));
    if !omit_remote_machines {
        settings.insert(
            "remoteMachines".into(),
            json!([
                { "id": "story-remote", "name": "Remote", "sshHost": "100.105.82.19", "sshPasswordSaved": true, "sshUser": "madda" },
                { "id": "story-studio", "name": "Studio", "sshHost": "studio.local", "sshPasswordSaved": true, "sshUser": "madda" }
            ]),
        );
    }
}

/// The Devices page a state is on.
fn page_of(state: &str) -> &'static str {
    match state {
        "remote-easy-connect"
        | "remote-ec-off"
        | "remote-qr"
        | "remote-advanced"
        | "remote-no-server"
        | "remote-deeplink-ec" => "easyConnect",
        state if state.starts_with("remote-tailscale") || state.starts_with("remote-ssh-") => {
            "easyConnect"
        }
        "remote-deeplink-tailscale" => "easyConnect",
        state
            if state.starts_with("remote-screen")
                && !state.starts_with("remote-screen-machine")
                && !is_screen_off(state) =>
        {
            "remoteScreen"
        }
        state if state.starts_with("remote-apps") => "outsideApps",
        _ => "remote",
    }
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    if !is_remote_state(state) {
        return None;
    }
    // Another Devices page by its id, or what a search finds.
    let page =
        std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_PAGE").unwrap_or_else(|_| page_of(state).into());
    let mut message = json!({ "initialTab": page });
    if let Ok(query) = std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_QUERY") {
        message["initialSearchQuery"] = json!(query);
    }
    // Only the deep-link states go through the open message; the others are page states the
    // page reads from `preview_state`, so they match the stories' clicks (no scroll).
    match state {
        "remote-deeplink-ec" => message["initialRemoteSection"] = json!("easyConnect"),
        "remote-deeplink-tailscale" => message["initialRemoteSection"] = json!("tailscale"),
        // The story's `story-remote` id is not a `remote-*` id, so the normalized list renumbers it.
        "remote-edit-machine" | "remote-edit-machine-advanced" => {
            message["initialRemoteMachineId"] = json!("remote-1")
        }
        "remote-machine-failed-sheet" => message["initialRemoteMachineId"] = json!("remote-2"),
        "remote-screen-machine"
        | "remote-screen-machine-off"
        | "remote-screen-machine-permission"
        | "remote-screen-machine-turning-on" => {
            message["initialRemoteMachineId"] = json!("remote-1")
        }
        _ => {}
    }
    Some(message)
}

pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    state != "remote-no-server"
}

fn encode_code(prefix: &str, code: &Value) -> String {
    use base64::Engine as _;
    let json = serde_json::to_string(code).unwrap_or_default();
    format!(
        "{prefix}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json)
    )
}

pub(super) fn rpc(path: &str, params: &Value) -> Result<Value, String> {
    FIXTURE.with(|fixture| {
        let mut fixture = fixture.borrow_mut();
        let fixture = fixture.get_or_insert_with(|| fixture_for("remote"));
        match path {
            "/api/tailcatStatus" => Ok(json!({ "status": fixture.easy_connect })),
            "/api/updateTailcatState" => {
                match params.get("kind").and_then(Value::as_str) {
                    Some("setEnabled") => {
                        let enabled = params.get("enabled").and_then(Value::as_bool) == Some(true);
                        fixture.easy_connect["enabled"] = json!(enabled);
                        fixture.easy_connect["running"] = json!(enabled);
                        fixture.easy_connect["token"] =
                            if enabled { json!(ADDRESS) } else { Value::Null };
                    }
                    Some("setPorts") => {
                        if let Some(ports) = params.get("ports").filter(|ports| ports.is_array()) {
                            fixture.easy_connect["ports"] = ports.clone();
                        }
                    }
                    Some("setAllowedClientKeys") => {
                        if let Some(keys) = params
                            .get("allowedClientKeys")
                            .filter(|keys| keys.is_array())
                        {
                            fixture.easy_connect["allowedClientKeys"] = keys.clone();
                        }
                    }
                    _ => {}
                }
                Ok(json!({ "status": fixture.easy_connect }))
            }
            "/api/remoteAccessStatus" => Ok(fixture.access.clone()),
            "/api/outsideApps" => Ok(fixture.apps.clone()),
            "/api/remoteScreenStatus" => Ok(fixture.screen.clone()),
            "/api/remoteScreenMicStatus" => Ok(fixture.mic_status.clone()),
            ep @ ("/api/remoteScreenMicInstall" | "/api/remoteScreenMicReload") => {
                let is_reload = ep == "/api/remoteScreenMicReload";
                fixture.mic_status["ready"] = json!(true);
                fixture.mic_status["driverInstalled"] = json!(true);
                fixture.mic_status["driverLoaded"] = json!(true);
                fixture.mic_status["updateAvailable"] = json!(false);
                fixture.mic_status["deviceName"] = json!("Ghostex Microphone");
                fixture.mic_status["installedVersion"] = fixture.mic_status["bundledVersion"]
                    .clone();
                fixture.screen["micDriver"] = fixture.mic_status.clone();
                Ok(json!({
                    "outcome": if is_reload { "reloaded" } else { "installed" },
                    "message": "Ghostex Microphone is ready.",
                    "status": fixture.mic_status,
                }))
            }
            "/api/remoteScreenMicUninstall" => {
                fixture.mic_status["ready"] = json!(false);
                fixture.mic_status["driverInstalled"] = json!(false);
                fixture.mic_status["driverLoaded"] = json!(false);
                fixture.mic_status["updateAvailable"] = json!(false);
                fixture.mic_status["deviceName"] = Value::Null;
                fixture.mic_status["installedVersion"] = Value::Null;
                fixture.screen["micDriver"] = fixture.mic_status.clone();
                Ok(json!({
                    "outcome": "uninstalled",
                    "message": "Ghostex Microphone was removed.",
                    "status": fixture.mic_status,
                }))
            }
            "/api/remoteScreenRevoke" => {
                let id = params.get("deviceId").cloned().unwrap_or(Value::Null);
                if let Some(devices) = fixture.screen["approvedDevices"].as_array_mut() {
                    devices.retain(|device| device.get("deviceId") != Some(&id));
                }
                Ok(json!({ "removed": true, "deviceId": id }))
            }
            "/api/remoteScreenResetPortalToken" => {
                fixture.screen["portalTokenSaved"] = json!(false);
                Ok(json!({ "cleared": true }))
            }
            "/api/enableSshAccess" => Ok(json!({
                "message": "The admin prompt was cancelled.",
                "outcome": "cancelled",
                "ssh": fixture.access["ssh"],
            })),
            "/api/installTailcat" => Ok(json!({ "status": fixture.easy_connect })),
            "/api/remotePairingCode" => {
                let computer = fixture.access["computerName"].clone();
                let user = fixture.access["username"].clone();
                let tailscale_code = json!({
                    "v": 1,
                    "name": computer,
                    "host": "laptop.tail1a2b.ts.net",
                    "ip": "100.77.81.4",
                    "port": 22,
                    "user": user,
                });
                let easy_connect_code = json!({
                    "v": 1,
                    "address": ADDRESS,
                    "name": computer,
                    "user": user,
                    "port": 58744,
                    "sshPort": 22,
                    "secret": "Iujwpx9qYo-HS_aPhRb64l",
                });
                // gxserver's shape: the QR's link and Copy as text's bare code.
                let entry = |prefix: &str, code: &Value| {
                    let text = encode_code(prefix, code);
                    json!({ "code": code, "payload": format!("https://ghostex.dev/pair#{text}"), "text": text })
                };
                let mut result = json!({ "tailscale": entry("ghostex-ts1:", &tailscale_code) });
                if fixture.easy_connect["enabled"] == json!(true) {
                    result["easyConnect"] = entry("ghostex-ec1:", &easy_connect_code);
                }
                Ok(result)
            }
            "/api/pairedDevices" => {
                Ok(json!({ "devices": fixture.devices, "pending": fixture.pending }))
            }
            // As server/src/remote_access/devices_shape.rs counts them.
            "/api/readDevicesShape" => {
                let platforms = fixture.devices.iter().map(|d| d["platform"].as_str());
                let phones = platforms.flatten().filter(|p| is_phone_platform(p)).count();
                let given = &fixture.screen["permissions"];
                let missing = ["screenRecording", "accessibility"].map(|p| given[p] == false);
                let mac = fixture.mic_status["platform"] == "macos";
                Ok(json!({
                    "phones": phones,
                    "computersLetIn": fixture.devices.len() - phones,
                    "links": 1,
                    "fallsBack": 0,
                    "helperMissing": usize::from(fixture.easy_connect["binaryFound"] == false),
                    "sshOff": usize::from(fixture.access["ssh"]["enabled"] == false),
                    "screenAllowed": fixture.screen["approvedDevices"].as_array().map(Vec::len),
                    "screenPermissionsMissing": missing.iter().filter(|off| **off).count(),
                    "microphoneInstalled":
                        usize::from(mac && fixture.mic_status["driverInstalled"] == true),
                }))
            }
            "/api/serverLinks" => Ok(json!({
                "links": [
                    { "serverId": "story-link", "name": "Windows Desk", "state": "linked", "outgoing": true, "incoming": true, "agentAccess": true },
                ],
            })),
            // Three pairings from before 11.0.1 still wait (tabs/remote/pair_again.rs), or a real
            // gxserver's answer saved to GHOSTEX_NATIVE_MODAL_DEMO_NOTICE.
            "/api/securityUpgradeNotice" => Ok(crate::security_upgrade_demo::saved_notice()
                .unwrap_or_else(|| json!({ "waiting": 3, "show": false }))),
            "/api/removePairedDevice" => {
                let id = params
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                fixture
                    .devices
                    .retain(|device| device.get("id").and_then(Value::as_str) != Some(id));
                Ok(json!({ "devices": fixture.devices }))
            }
            // Settings > Permissions' log (tabs/security.rs): 2,110 entries, the newest three listed
            // once it is unfolded (`limit` above 0). `GHOSTEX_NATIVE_MODAL_DEMO_SECURITY_LOG_BROKEN=1`
            // answers with a broken chain.
            "/api/securityLog" => {
                let check = if std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_SECURITY_LOG_BROKEN")
                    .is_ok_and(|value| value == "1")
                {
                    json!({ "intact": false, "entries": 2110, "problem": { "message": "Entry 1,482 no longer matches the one after it." } })
                } else {
                    json!({ "intact": true, "entries": 2110 })
                };
                let entries = if params.get("limit").and_then(Value::as_u64).unwrap_or(100) == 0 {
                    json!([])
                } else {
                    json!([
                        { "summary": "Pair an iPhone that calls itself \"Mo's iPhone\"", "outcome": "approved", "atMs": 1794268800000_i64, "actor": { "kind": "device", "label": "Mo's iPhone" } },
                        { "summary": "Turn on Easy Connect", "outcome": "approved", "atMs": 1794265200000_i64, "actor": { "kind": "session", "label": "Fix login bug" } },
                        { "summary": "Let one more device connect through Easy Connect", "outcome": "denied", "atMs": 1794261600000_i64, "actor": { "kind": "session", "label": "Release checks" } },
                    ])
                };
                Ok(json!({ "check": check, "entries": entries }))
            }
            // Settings > Agent Permissions: what agents changed here, and a GBot with its own level.
            "/api/agentControls" if params["op"] == "changes" => Ok(json!({ "changes": [
                { "id": 2, "title": "Theme", "detail": "Light to Dark", "who": "Fix login bug", "atMs": 1794268800000_i64, "undoneAtMs": null, "undoneBy": null, "canUndo": true },
                { "id": 1, "title": "Terminal font size", "detail": "13 to 14", "who": "Release checks", "atMs": 1794261600000_i64, "undoneAtMs": 1794265200000_i64, "undoneBy": "You", "canUndo": false },
            ] })),
            "/api/gbots" if params["op"] == "list" => Ok(json!({ "bots": [
                { "botId": "bot-demo", "name": "Researcher", "agentId": "claude", "projectId": "", "approval": "ask", "followsLevel": false, "followedLevel": "ask-risky", "followedLevelLabel": "Ask for risky things" },
            ] })),
            other => {
                // In the log too: a film of a page that only got this proves nothing about it.
                eprintln!("no made-up answer: {other}");
                Err(format!("Story gxserver has no handler for {other}."))
            }
        }
    })
}

/// `probeRemoteGxserverInstall`: the story machine runs gxserver 0.9.3.
pub(super) fn answers(message: &Value) -> Vec<Value> {
    // Settings > Devices asks for every computer's icon: this one unpicked (its Apple logo), the
    // connected story machine (an Arch Linux computer) unpicked too; a pick comes back as picked.
    if message.get("type").and_then(Value::as_str) == Some("computerIcon") {
        let mut picked = json!({ "local": null, "remote-1": null });
        if message.get("op").and_then(Value::as_str) == Some("set")
            && let Some(id) = message.get("machineId").and_then(Value::as_str)
        {
            let icon = message
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or_default();
            picked[id] = if icon.is_empty() {
                Value::Null
            } else {
                json!(icon)
            };
        }
        return vec![json!({
            "type": "computerIcons",
            "picked": picked,
            "defaultAssets": {
                "local": "titlebar/computers/brand-apple.svg",
                "remote-1": "titlebar/computers/brand-arch.svg",
            },
            "localDefaultAsset": "titlebar/computers/brand-apple.svg",
            "connected": ["remote-1"],
        })];
    }
    // Settings > Devices opened: the app answers with each saved machine's connection state (the
    // first connected, the second not), which the Remote machines tab counts as 1/2.
    if message.get("type").and_then(Value::as_str) == Some("remoteAppUpdate")
        && message.get("op").and_then(Value::as_str) == Some("refreshAll")
    {
        if failed_machine_state() {
            return vec![json!({
                "type": "remoteMachineConnectStates",
                "states": { "remote-1": "connected", "remote-2": "installFailed", "remote-3": "connected" },
                "messages": { "remote-2": "Ghostex on that machine answers, but it can't find its session program (zmx), so new sessions there can't start." },
            })];
        }
        // Remote screen off on the connected machine: its dialog offers Turn on (Q1513), or
        // Turning on while the switch is on its way.
        let state = STATE.with(|state| state.borrow().clone());
        if state.starts_with("remote-screen-machine-")
            && state != "remote-screen-machine-permission"
        {
            let turning_on = state == "remote-screen-machine-turning-on";
            return vec![json!({
                "type": "remoteMachineConnectStates",
                "states": { "remote-1": "connected", "remote-2": "sshFailed" },
                "remoteScreen": [],
                "remoteScreenOff": ["remote-1"],
                "remoteScreenTurningOn": if turning_on { json!(["remote-1"]) } else { json!([]) },
            })];
        }
        return vec![json!({
            "type": "remoteMachineConnectStates",
            "states": { "remote-1": "connected", "remote-2": "sshFailed" },
            "remoteScreen": ["remote-1"],
        })];
    }
    if message.get("type").and_then(Value::as_str) != Some("probeRemoteGxserverInstall") {
        return Vec::new();
    }
    let Some(id) = message.get("remoteMachineId").and_then(Value::as_str) else {
        return Vec::new();
    };
    // Answers sent in one go reach the page as its last one only (the app's probes return one by
    // one over SSH), so the failing-machine stories answer for Macbook alone.
    if failed_machine_state() && id != "remote-2" {
        return Vec::new();
    }
    vec![json!({
        "installed": true,
        "managed": failed_machine_state(),
        "remoteMachineId": id,
        "type": "remoteGxserverInstallState",
        "version": "0.9.3",
    })]
}
