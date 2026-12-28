//! Preview fixtures for the Extensions and Accounts Settings pages: the settings and hydrate fields
//! they read (`customViews`, `hud.projectViewProjects`, `hud.projectViewSpaces`), a scripted
//! gxserver for `/api/listExtensions`, `/api/extensionsCatalog`, `/api/extensionStoreContent` (a
//! Store entry's README and CHANGELOG), the extension state calls and `/api/agentAccounts`, and the
//! icons the page fetches. The
//! fixtures are the ones the React reference screenshots were taken with
//! (settings_fixture/extensions.json and accounts.json).
//!
//! States: `extensions` (the page), `extensions-store` (scrolled to the store), `extensions-views`
//! (scrolled to Your views), `extensions-filter` (a filtered page), `extensions-experimental` (the
//! Experimental group alone), `extensions-empty` (a filter
//! nothing matches), `extensions-loading`, `extensions-error`, `extensions-detail` (an installed
//! extension's page), `extensions-store-detail` (a Store page with its README), `extensions-consent`
//! (the install consent over the Store page), `extensions-folder-install` (Install from folder…'s
//! consent, nothing ticked), `extensions-view-editor` (the Configure view deep
//! link), `extensions-templates` (Add view), `extensions-scope` (the Choose where it's shown deep
//! link), `extensions-scope-menu` (its picker open), `extensions-arrange` (Arrange views), `extensions-delete-view` (Delete
//! confirmation over the Configure view deep link),
//! `extensions-select` (the type filter open), `extensions-offline` (no gxserver),
//! `extensions-header-buttons` (opened from the header ⋯ menu's Customize header buttons);
//! `accounts`,
//! `accounts-editor` (an account's pane), `accounts-advanced` (its Advanced open),
//! `accounts-fable-reset` (an account's pane with a Fable-only reset; `-confirm` asks to use it),
//! `accounts-editor-actions` (scrolled to its buttons), `accounts-remove` (the Remove
//! confirmation), `accounts-needs-sign-in` (an account whose login stopped working),
//! `accounts-antigravity` (the Antigravity entry's pane), `accounts-antigravity-signed-out` (the
//! same after the Antigravity CLI signed out), `accounts-antigravity-signed-out-waiting` /
//! `-signed-out-checking` (its Sign in waiting for the code, then checking it),
//! `accounts-antigravity-switching` (Switch Google account waiting), `accounts-antigravity-kept`
//! (a Switch that ended without a page),
//! `accounts-disabled` (an account the user turned off), `accounts-order` (turned-off
//! accounts between working ones, which the list shows last),
//! `accounts-reconnect` (its sign-in waiting), `accounts-code` (waiting with the code box and
//! Details open), `accounts-connected`, `accounts-wrong` (signed in to another account),
//! `accounts-blockers` (Codex sessions to pause), `accounts-defaults` / `accounts-rules` (Claude
//! rules), `accounts-add`, `accounts-add-codex`, `accounts-add-wizard` (Add account's first step;
//! `accounts-add-pick` is the same), `accounts-add-wizard-codex` (Codex's sign-in as step 2),
//! `accounts-add-wizard-grok-signin` (Grok Build's own login waiting in the browser),
//! `accounts-add-wizard-copilot-code` (the Copilot CLI's GitHub code),
//! `accounts-add-wizard-copilot-usage` (then Copilot's usage code),
//! `accounts-add-wizard-antigravity` (Antigravity's code box), `accounts-add-wizard-done` (the
//! receipt), `accounts-add-antigravity` / `accounts-add-grok` (their step 2 already signed in),
//! `accounts-grok` (the Grok Build entry), `accounts-grok-signed-out`, `accounts-add-waiting`, `accounts-menu` (the
//! helper's ⋯ menu), `accounts-guide`, `accounts-connect` (a sign-in in progress),
//! `accounts-uninstall`, `accounts-error`, `accounts-loading`, `accounts-empty` (no saved
//! accounts), `accounts-swap-missing` (Claude Swap missing and Codex Swap's install failed: the
//! setup rows at the top).
use serde_json::{Map, Value, json};
use std::cell::RefCell;

const EXTENSIONS: &str = include_str!("settings_fixture/extensions.json");
const ACCOUNTS: &str = include_str!("settings_fixture/accounts.json");

thread_local! {
    /// The installed list as the scripted gxserver keeps it, so toggles stick.
    static INSTALLED: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
    static ACCOUNT_STATE: RefCell<Option<Value>> = const { RefCell::new(None) };
}

fn extensions() -> Value {
    serde_json::from_str(EXTENSIONS).unwrap_or(Value::Null)
}

fn accounts() -> Value {
    ACCOUNT_STATE.with(|state| {
        state
            .borrow_mut()
            .get_or_insert_with(|| {
                let mut data: Value = serde_json::from_str(ACCOUNTS).unwrap_or(Value::Null);
                relative_resets(&mut data);
                data
            })
            .clone()
    })
}

/// The fixture writes reset times as `in:<minutes>` so the page always shows "resets in 2h 14m".
fn relative_resets(data: &mut Value) {
    let Some(accounts) = data["accounts"].as_array_mut() else {
        return;
    };
    for window in accounts
        .iter_mut()
        .filter_map(|account| account["usage"].as_array_mut())
        .flatten()
    {
        if let Some(minutes) = window["resetsAt"]
            .as_str()
            .and_then(|reset| reset.strip_prefix("in:"))
            .and_then(|minutes| minutes.parse::<i64>().ok())
        {
            let at = chrono::Utc::now()
                + chrono::Duration::minutes(minutes)
                + chrono::Duration::seconds(30);
            window["resetsAt"] = json!(at.to_rfc3339());
        }
    }
}

fn installed() -> Vec<Value> {
    INSTALLED.with(|list| {
        list.borrow_mut()
            .get_or_insert_with(|| {
                extensions()["installed"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
            })
            .clone()
    })
}

fn set_installed(next: Vec<Value>) {
    INSTALLED.with(|list| *list.borrow_mut() = Some(next));
}

/// Whether a state belongs to these pages.
pub(super) fn owns(state: &str) -> bool {
    state.starts_with("extensions") || state.starts_with("accounts")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    if !owns(state) {
        return;
    }
    let fixture = extensions();
    settings.insert("customViews".into(), fixture["customViews"].clone());
    if matches!(
        state,
        "accounts-editor-actions" | "accounts-remove" | "accounts-menu" | "accounts-uninstall"
    ) {
        settings.insert(
            "settingsModalNavigation".into(),
            json!({ "activeTab": "accounts", "scrollTopByTab": { "accounts": 420 }, "version": 1 }),
        );
    }
    // The hub section sits under every provider's accounts, at the bottom of the list.
    if state == "accounts-hub-list" {
        settings.insert(
            "settingsModalNavigation".into(),
            json!({ "activeTab": "accounts", "scrollTopByTab": { "accounts": 1400 }, "version": 1 }),
        );
    }
}

pub(super) fn extend_sidebar_state(message: &mut Value) {
    let fixture = extensions();
    message["hud"]["projectViewProjects"] = fixture["projectViewProjects"].clone();
    message["hud"]["projectViewSpaces"] = fixture["projectViewSpaces"].clone();
}

/// The `open` message of a state.
pub(super) fn open_message(state: &str) -> Option<Value> {
    match state {
        "extensions-view-editor" | "extensions-delete-view" => Some(json!({
            "initialTab": "extensions",
            "initialCustomViewId": "custom-view-tasks",
        })),
        "extensions-scope" | "extensions-scope-menu" => Some(json!({
            "initialTab": "extensions",
            "initialViewScopeKey": "official:kanban",
        })),
        // The header ⋯ menu's Customize header buttons row, with the message the app sends
        // (titlebar/settings_and_action_state.rs `open_gpui_settings_header_buttons`).
        "extensions-header-buttons" => Some(json!({
            "initialTab": "extensions",
            "initialExtensionsTab": "panelsMenus",
            "initialSection": "official",
        })),
        // `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` opens the page with that Settings search.
        state if state.starts_with("extensions") => Some(json!({
            "initialTab": "extensions",
            "initialSearchQuery": super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_QUERY"),
        })),
        state if state.starts_with("accounts") => Some(json!({ "initialTab": "accounts" })),
        _ => None,
    }
}

pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    owns(state) && state != "extensions-offline"
}

/// What the scripted gxserver does with a call.
pub(super) enum Answer {
    /// Not one of these pages' endpoints.
    NotMine,
    /// Never answers (the loading states).
    Never,
    Reply(Result<Value, String>),
}

pub(super) fn rpc(state: &str, path: &str, params: &Value) -> Answer {
    match path {
        "/api/listExtensions" | "/api/extensionsCatalog" if state == "extensions-loading" => {
            Answer::Never
        }
        "/api/listExtensions" | "/api/extensionsCatalog" if state == "extensions-error" => {
            Answer::Reply(Err("The extension registry could not be read.".to_string()))
        }
        "/api/listExtensions" => Answer::Reply(Ok(json!({ "extensions": installed() }))),
        "/api/extensionsCatalog" => {
            let fixture = extensions();
            Answer::Reply(Ok(json!({
                "catalog": fixture["catalog"],
                "source": "remote",
                "url": fixture["catalogUrl"],
            })))
        }
        "/api/extensionStoreContent" => {
            let fixture = extensions();
            Answer::Reply(Ok(json!({
                "id": params["id"],
                "readme": fixture["readme"],
                "changelog": fixture["changelog"],
            })))
        }
        "/api/updateExtensionState" => {
            let id = params["id"].as_str().unwrap_or_default();
            let mut list = installed();
            let Some(extension) = list.iter_mut().find(|extension| extension["id"] == id) else {
                return Answer::Reply(Err(format!("Extension {id} is not installed.")));
            };
            if let Some(patch) = params["patch"].as_object() {
                for (key, value) in patch {
                    extension["state"][key] = value.clone();
                }
            }
            let answer = json!({ "extension": extension.clone() });
            set_installed(list);
            Answer::Reply(Ok(answer))
        }
        "/api/uninstallExtension" => {
            let id = params["id"].as_str().unwrap_or_default().to_string();
            let list: Vec<Value> = installed()
                .into_iter()
                .filter(|extension| extension["id"] != id.as_str())
                .collect();
            set_installed(list);
            Answer::Reply(Ok(json!({ "id": id, "uninstalled": true })))
        }
        "/api/installExtension" => {
            let id = params["id"].as_str().unwrap_or_default();
            let fixture = extensions();
            let Some(entry) = fixture["catalog"]["extensions"]
                .as_array()
                .and_then(|entries| entries.iter().find(|entry| entry["name"] == id))
                .cloned()
            else {
                return Answer::Reply(Err(format!("{id} is not in the catalog.")));
            };
            let extension = json!({
                "id": id,
                "manifest": entry,
                "runtime": { "state": "stopped" },
                "state": {
                    "enabled": true,
                    "grantedPermissions": entry["permissions"],
                    "pinned": false,
                    "placement": entry["defaultPlacement"],
                    "preferences": {},
                    "storage": {},
                    "terminalPlacement": "splitRight",
                    "version": entry["version"],
                },
            });
            let mut list: Vec<Value> = installed()
                .into_iter()
                .filter(|existing| existing["id"] != id)
                .collect();
            list.push(extension.clone());
            set_installed(list);
            Answer::Reply(Ok(json!({ "extension": extension })))
        }
        "/api/agentAccounts" => accounts_rpc(state, params),
        // Themes' AI card: who draws a designed theme's artwork (server/src/chief/theme_design.rs),
        // `GHOSTEX_NATIVE_MODAL_DEMO_ARTIST` = codex (the default), gemini or code.
        "/api/chief" if params["op"] == "themeArtist" => {
            let artist = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_ARTIST");
            let artist = match artist.as_str() {
                "gemini" => "gemini",
                "code" => "code",
                _ => "codex",
            };
            let note = "The artwork is drawn with what you already have: a Codex account, Gemini through Antigravity, or code.";
            Answer::Reply(Ok(json!({ "artist": artist, "note": note })))
        }
        _ => Answer::NotMine,
    }
}

/// Kubuntu VM's accounts in the `machines-computers` preview: Work (`claude-1`) signed out there and
/// marked Not used until Use here again clears it.
pub(super) fn computers_remote_accounts(params: &Value) -> Value {
    use std::sync::atomic::{AtomicBool, Ordering};
    static NOT_USED: AtomicBool = AtomicBool::new(true);
    if params["operation"] == "setSignInIgnored" {
        NOT_USED.store(params["ignored"] == true, Ordering::SeqCst);
    }
    let mut data = accounts();
    if let Some(accounts) = data["accounts"].as_array_mut() {
        for account in accounts.iter_mut().filter(|a| a["id"] == "claude-1") {
            account["status"] = json!("loginRequired");
            account["signInIgnored"] = json!(NOT_USED.load(Ordering::SeqCst));
        }
    }
    data
}

/// `accounts-token` (made, with one computer of each kind), `accounts-token-none`,
/// `accounts-token-paste` (its form open), `accounts-token-paste-refused`, `accounts-token-no-day`
/// (pasted without its day), `accounts-token-waiting`, `accounts-token-ending`, `accounts-token-cover` (the token took over)
/// and `accounts-token-cover-list` (the same in the account list): gxserver's `longTokens` answer.
fn long_tokens(state: &str) -> Value {
    let computer = |id: &str, name: &str, allowed: bool, state: &str, detail: &str| {
        json!({
            "serverId": id, "name": name, "allowed": allowed, "connected": state != "waiting",
            "state": state, "detail": (!detail.is_empty()).then_some(detail),
        })
    };
    let token = match state {
        "accounts-token-none" | "accounts-token-paste" | "accounts-token-paste-refused" => json!({
            "state": "none",
            "computers": [computer("S2a", "home-server", false, "off", "")],
        }),
        "accounts-token-waiting" => json!({
            "state": "waiting",
            "authUrl": "https://claude.ai/oauth/authorize",
            "computers": [computer("S2a", "home-server", false, "off", "")],
        }),
        "accounts-token-no-day" => json!({
            "state": "ready",
            "addedAt": "2026-12-27T09:00:00Z",
            "computers": [computer("S2a", "home-server", false, "off", "")],
        }),
        _ => json!({
            "state": "ready",
            "madeAt": "2026-12-27T09:00:00Z",
            "endsAt": "2027-12-27T09:00:00Z",
            "boxes": true,
            "computers": [
                computer("S2a", "home-server", true, "ready",
                    "Chats there run on this account without a sign-in."),
                computer("S2b", "laptop", true, "signedInThere", "Signed in there, no token needed."),
                computer("S2c", "office-server", true, "waiting", "Sent when office-server connects."),
                computer("S2d", "studio", false, "off", ""),
            ],
        }),
    };
    let mut token = token;
    token["nightCover"] = json!(state == "accounts-token-cover");
    token["accountId"] = json!("claude-1");
    token["name"] = json!("Work");
    json!({ "longTokens": [token] })
}

fn accounts_rpc(state: &str, params: &Value) -> Answer {
    if state == "accounts-loading" {
        return Answer::Never;
    }
    if state == "accounts-error" && params["operation"] != "helperStatus" {
        return Answer::Reply(Err("cswap list failed: permission denied".to_string()));
    }
    if state.starts_with("accounts-token")
        && params["operation"]
            .as_str()
            .is_some_and(|operation| operation.starts_with("longToken"))
    {
        return Answer::Reply(Ok(long_tokens(state)));
    }
    let mut data = accounts();
    if state == "accounts-token-held"
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        for account in accounts.iter_mut().filter(|a| a["id"] == "claude-1") {
            account["longToken"] =
                json!({ "endsAt": "2027-12-27T09:00:00Z", "endsSoon": false, "from": "Desk" });
        }
    }
    // The sign-in ended at night and the token took over (gxserver's `longToken.nightCover`).
    if state.starts_with("accounts-token-cover")
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        for account in accounts.iter_mut().filter(|a| a["id"] == "claude-1") {
            account["longToken"] = json!({
                "endsAt": "2027-12-27T09:00:00Z", "endsSoon": false, "from": null,
                "nightCover": { "since": "2026-12-27T01:12:00Z", "signInEndedAt": "2026-12-27T01:10:00Z" },
            });
        }
    }
    // Sign in once a year: normal sign-ins with their days, or a year's.
    if state.starts_with("accounts-year")
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        // Eight accounts, to see that the screen after the wizard stays calm.
        if matches!(state, "accounts-year-done-8" | "accounts-year-done-mixed")
            && let Some(first) = accounts.iter().find(|a| a["provider"] == "claude").cloned()
        {
            for (at, name) in ["Agency", "Open source", "Research", "Spare"]
                .iter()
                .enumerate()
            {
                let mut more = first.clone();
                more["id"] = json!(format!("claude-more-{at}"));
                more["name"] = json!(name);
                more["selector"] = json!((at + 6).to_string());
                more["email"] = json!(format!("more{}@example.com", at + 1));
                // One was approved earlier, and one was skipped.
                if state == "accounts-year-done-mixed" {
                    more["yearUntil"] = if at == 1 {
                        json!("14 Nov 2027")
                    } else {
                        Value::Null
                    };
                    more["yearWaits"] = json!(at == 2);
                }
                accounts.push(more);
            }
        }
        let year = matches!(state, "accounts-year-on" | "accounts-year-ends");
        let days = match state {
            "accounts-year-on" => [365, 365, 365, 365],
            "accounts-year-ends" => [29, 29, 29, 29],
            _ => [17, 9, 24, 0],
        };
        let claude = accounts
            .iter_mut()
            .filter(|a| a["provider"] == "claude" && a["status"] != "disabled");
        for (account, days) in claude.zip(days) {
            if days == 0 && !year {
                continue;
            }
            if year && account["status"] != "ready" {
                let at = chrono::Utc::now() + chrono::Duration::minutes(95);
                account["status"] = json!("ready");
                account["usageError"] = Value::Null;
                account["usage"] = json!([
                    { "id": "fiveHour", "label": "5h", "usedPercent": 23.0, "limitWindowSeconds": 18_000, "resetsAt": at.to_rfc3339() },
                    { "id": "sevenDay", "label": "7d", "usedPercent": 31.0, "limitWindowSeconds": 604_800, "resetsAt": (at + chrono::Duration::days(3)).to_rfc3339() },
                ]);
            }
            let at = chrono::Utc::now() + chrono::Duration::hours(days * 24 + 2);
            account["signInEndsAt"] = json!(at.to_rfc3339());
            account["signInEndsSoon"] = json!(false);
        }
    }
    if state == "accounts-empty" || state == "theme-no-codex" {
        data["accounts"] = json!([]);
    }
    // Sign-ins with an end day: Work's in four weeks, the next Claude account's in three days
    // (gxserver's `signInEndsAt` and `signInEndsSoon`).
    if state == "accounts-sign-in-ends"
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        let at =
            |days: i64| (chrono::Utc::now() + chrono::Duration::hours(days * 24 + 2)).to_rfc3339();
        let claude = accounts
            .iter_mut()
            .filter(|a| a["provider"] == "claude" && a["status"] == "ready");
        for (account, days) in claude.zip([27, 3]) {
            account["signInEndsAt"] = json!(at(days));
            account["signInEndsSoon"] = json!(days <= 7);
        }
    }
    // GitHub #1656: Work has a reset that only covers Fable (gxserver's `scope`) and, expiring
    // later, one that covers all usage.
    if state.starts_with("accounts-fable-reset")
        && let Some(work) = data["accounts"]
            .as_array_mut()
            .and_then(|accounts| accounts.iter_mut().find(|a| a["id"] == "claude-1"))
    {
        let at = |hours: i64| (chrono::Utc::now() + chrono::Duration::hours(hours)).to_rfc3339();
        work["resetCredits"] = json!(2);
        work["resetCreditDetails"] = json!([
            {"id": "grant_fable", "expiresAt": at(52), "clears": ["seven_day_overage_included"], "scope": "Fable"},
            {"id": "grant_all", "expiresAt": at(124), "clears": ["five_hour", "seven_day", "seven_day_overage_included"]},
        ]);
    }
    if state == "accounts-swap-missing" {
        data["helperTools"] = json!([
            {
                "provider": "claude", "installed": false, "actions": ["install"],
                "installPlan": "Downloads Claude Swap from GitHub, checks that it arrived intact and sets it up for you. No password needed.",
                "job": null,
            },
            {
                "provider": "codex", "installed": false, "actions": ["install"],
                "installPlan": "Downloads Codex Swap from GitHub, checks that it arrived intact and sets it up for you. No password needed.",
                "job": {
                    "action": "install", "status": "failed",
                    "error": "curl: (28) Failed to connect to github.com port 443: Operation timed out",
                    "output": "Downloading codex-swap for aarch64-apple-darwin…",
                    "finishedAt": "2026-11-17T10:00:00Z",
                },
            },
        ]);
        if let Some(helpers) = data["helpers"].as_array_mut() {
            for helper in helpers {
                helper["installed"] = json!(false);
            }
        }
    }
    // Turned-off accounts in the middle of the slots: the list shows them last.
    if state == "accounts-order"
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        for account in accounts
            .iter_mut()
            .filter(|account| account["id"] == "claude-2" || account["id"] == "codex-2")
        {
            account["userDisabled"] = json!(true);
            account["status"] = json!("disabled");
        }
    }
    // The Antigravity entry (read from the Antigravity CLI's status line): its Claude/GPT windows
    // beside its Gemini 5h and 7d.
    // `accounts-antigravity-signed-out`: the same entry after the Antigravity CLI signed out.
    if state.starts_with("accounts-antigravity")
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        let signed_out = state.starts_with("accounts-antigravity-signed-out");
        let window = |id: &str, label: &str, seconds: i64, model: Option<&str>, used: i64| {
            let minutes = if seconds == 18_000 { 134 } else { 5_940 };
            let at = chrono::Utc::now() + chrono::Duration::minutes(minutes);
            json!({
                "id": id, "label": label, "usedPercent": used, "limitWindowSeconds": seconds,
                "resetsAt": at.to_rfc3339(), "model": model,
            })
        };
        accounts.push(json!({
            "id": "antigravity-1", "provider": "antigravity", "usageOnly": true,
            "name": "you@example.com", "email": "you@example.com", "plan": "Google AI Pro",
            "registered": true, "status": if signed_out { "loginRequired" } else { "ready" },
            "usageError": signed_out.then_some("The Antigravity CLI on this computer is signed out. Sign in to Antigravity, then try again."),
            "showInTitlebar": true, "selector": "", "color": "neutral", "eligible": false,
            // Signed out, the CLI reads no usage.
            "usage": if signed_out { json!([]) } else { json!([
                window("fiveHour", "5h", 18_000, None, 38),
                window("sevenDay", "7d", 604_800, None, 19),
                window("3p-5h", "Claude/GPT 5h", 18_000, Some("Claude/GPT"), 65),
                window("3p-weekly", "Claude/GPT 7d", 604_800, Some("Claude/GPT"), 0),
            ]) },
        }));
    }
    // The Grok Build entry (Grok Build's own sign-in on this computer): its shared weekly limit,
    // plan and pay-as-you-go details, the shape gxserver lists from Grok Build's billing service.
    // `accounts-grok-signed-out`: the same entry once Grok Build's sign-in expired.
    if state.starts_with("accounts-grok")
        && let Some(accounts) = data["accounts"].as_array_mut()
    {
        let signed_out = state == "accounts-grok-signed-out";
        let at = chrono::Utc::now() + chrono::Duration::minutes(4 * 24 * 60 + 300);
        accounts.push(json!({
            "id": "grok-1", "provider": "grok", "usageOnly": true,
            "name": "grok.fixture@example.com", "email": "grok.fixture@example.com",
            "plan": "SuperGrok Heavy", "registered": true,
            "status": if signed_out { "loginRequired" } else { "ready" },
            "usageError": signed_out.then_some("Grok Build's sign-in on this computer has expired. Open Grok Build so it renews it, then Refresh."),
            "showInTitlebar": true, "selector": "", "color": "neutral", "eligible": false,
            "usage": if signed_out { json!([]) } else { json!([{
                "id": "sevenDay", "label": "7d", "usedPercent": 37.5, "limitWindowSeconds": 604_800,
                "resetsAt": at.to_rfc3339(),
            }]) },
            "details": if signed_out { json!([]) } else { json!([
                { "label": "Pay as you go", "value": "$12.34 of $50.00" },
                { "label": "Prepaid balance", "value": "$25.00" },
            ]) },
        }));
    }
    // A CLIProxyAPI hub (the extension on) with two Claude accounts and a Codex one cooling down.
    if state.starts_with("accounts-hub") {
        let window = |id: &str, label: &str, used: f64, seconds: i64, minutes: i64| {
            let at = chrono::Utc::now() + chrono::Duration::minutes(minutes);
            json!({ "id": id, "label": label, "usedPercent": used, "limitWindowSeconds": seconds, "resetsAt": at.to_rfc3339() })
        };
        data["cliproxyHubs"] = json!([{
            "id": "hub-preview", "label": "Home hub", "customLabel": "Home hub",
            "url": "http://127.0.0.1:8317", "host": "127.0.0.1:8317", "hasManagementKey": true,
            "sessionAffinity": true, "routingStrategy": "fill-first",
            "status": "ready", "error": null, "updatedAt": chrono::Utc::now().to_rfc3339(),
            "accounts": [
                { "id": "hub-preview:a1", "authIndex": "a1", "fileName": "claude-sam.json", "canManage": true, "provider": "claude", "name": "sam@example.com", "plan": null, "status": "ready",
                  "usage": [window("fiveHour", "5h", 90.0, 18_000, 70), window("sevenDay", "7d", 41.0, 604_800, 5_000)] },
                { "id": "hub-preview:a2", "authIndex": "a2", "fileName": "claude-alex.json", "canManage": true, "provider": "claude", "name": "alex@example.com", "plan": null, "status": "ready",
                  "usage": [window("fiveHour", "5h", 12.0, 18_000, 200), window("sevenDay", "7d", 33.0, 604_800, 7_000)] },
                { "id": "hub-preview:a3", "authIndex": "a3", "fileName": "codex-kim.json", "canManage": true, "provider": "codex", "name": "kim@example.com", "plan": "plus", "status": "coolingDown",
                  "statusMessage": "quota exhausted", "nextRetryAfter": (chrono::Utc::now() + chrono::Duration::minutes(70)).to_rfc3339(),
                  "usage": [window("primary", "5h", 100.0, 18_000, 70)] }
            ]
        }]);
    }
    match params["operation"].as_str() {
        Some("setTitlebar") => {
            let id = params["id"].as_str().unwrap_or_default();
            if let Some(account) = data["accounts"]
                .as_array_mut()
                .and_then(|accounts| accounts.iter_mut().find(|account| account["id"] == id))
            {
                account["showInTitlebar"] = params["shown"].clone();
            }
            ACCOUNT_STATE.with(|stored| *stored.borrow_mut() = Some(data.clone()));
        }
        Some("setEnabled") => {
            let id = params["id"].as_str().unwrap_or_default();
            let enabled = params["enabled"].as_bool() == Some(true);
            if let Some(account) = data["accounts"]
                .as_array_mut()
                .and_then(|accounts| accounts.iter_mut().find(|account| account["id"] == id))
            {
                account["userDisabled"] = json!(!enabled);
                account["status"] = json!(if enabled { "ready" } else { "disabled" });
            }
            ACCOUNT_STATE.with(|stored| *stored.borrow_mut() = Some(data.clone()));
        }
        Some("defaults") => {
            if let Some(provider) = params["provider"].as_str() {
                data["defaults"][provider] = params["policy"].clone();
                ACCOUNT_STATE.with(|stored| *stored.borrow_mut() = Some(data.clone()));
            }
        }
        Some("setupStatus") if state == "accounts-connect" => {
            data["setupJobs"] = json!([{
                "createdAt": 1,
                "id": "job-1",
                "provider": "claude",
                "email": "new@example.com",
                "status": "signingIn",
                "url": "https://claude.ai/oauth/authorize",
                "output": "Opening the sign-in page…",
                "acknowledged": false,
            }]);
        }
        Some("helperStatus") if state == "accounts-uninstall" => {}
        _ => {}
    }
    Answer::Reply(Ok(data))
}

/// The files the page fetches over HTTP (icons).
pub(super) fn http_get(url: &str) -> Result<Vec<u8>, String> {
    let fixture = extensions();
    let text = if url.starts_with("/ext/") {
        fixture["icon"].as_str().unwrap_or_default()
    } else {
        return Err("The request failed with HTTP 404.".to_string());
    };
    Ok(text.as_bytes().to_vec())
}
