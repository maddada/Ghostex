//! Preview fixtures for the Cloud Boxes Settings page: a scripted `/api/agentbox` with the data of
//! the Storybook `CloudBoxes` story (Docker ready, Hetzner logged in but not prepared, one
//! registered server, two boxes).
//!
//! States: `cloud-boxes` (the page), `cloud-boxes-add-server` (the Add Server form open),
//! `cloud-boxes-missing` (agentbox not installed), `cloud-boxes-error` (gxserver has no
//! `/api/agentbox` and no `/api/cloudBoxes`), `cloud-boxes-loading` (status never answers), `cloud-boxes-windows`
//! (`supported: false`), `cloud-boxes-offline` (no gxserver).
//!
//! The Cloud Boxes part (`/api/cloudBoxes`): Instabox and Agent 37 connected, Boat not, this month
//! and today under their limits, three boxes with a chat and two for builds, and three agent
//! accounts. `cloud-boxes-not-connected` has no service and no box, `cloud-boxes-cap-warning` is
//! past 80% of the monthly limit, `cloud-boxes-cap-reached` at it with a refused key,
//! `cloud-boxes-day-reached` past a daily limit that was raised, `cloud-boxes-many` has twelve
//! boxes, `cloud-boxes-prices` the price pop-up open, `cloud-boxes-advanced` the Advanced fold open.
use serde_json::{Value, json};

pub(super) fn owns(state: &str) -> bool {
    state.starts_with("cloud-boxes")
}

/// The page is in the rail only while its extension is on, and that is off by default.
pub(super) fn story_settings(state: &str, settings: &mut serde_json::Map<String, Value>) {
    if owns(state) || state == "page-cloudboxes" {
        settings.insert("cloudBoxesEnabled".into(), json!(true));
        if !new_here(state) {
            settings.insert("cloudBoxesMonthlyCapUsd".into(), json!(60));
        }
    }
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    owns(state).then(|| {
        let mut message = json!({ "initialTab": "cloudBoxes" });
        // `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` opens the page with that Settings search.
        let query = super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_QUERY");
        if !query.is_empty() {
            message["initialSearchQuery"] = json!(query);
        }
        if state == "cloud-boxes-advanced" {
            message["initialSection"] = json!("providers");
        }
        message
    })
}

pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    owns(state) && state != "cloud-boxes-offline"
}

fn status(state: &str) -> Value {
    match state {
        "cloud-boxes-missing" | "cloud-boxes-not-connected" => json!({
            "supported": true, "installed": false, "providers": [],
            "installCommand": "npm install -g @madarco/agentbox@0.38.0 && agentbox install"
        }),
        "cloud-boxes-windows" => json!({ "supported": false, "installed": false, "providers": [] }),
        _ => json!({
            "supported": true,
            "installed": true,
            "version": "0.38.0",
            "dockerReady": true,
            "portlessInstalled": false,
            "agentSignIns": { "claude": false, "codex": true },
            "providers": [
                { "id": "docker", "kind": "local", "ready": true, "configured": true, "prepared": true },
                { "id": "hetzner", "kind": "cloud", "ready": false, "configured": true, "prepared": false },
                { "id": "vercel", "kind": "cloud", "ready": false, "configured": false, "prepared": false },
                { "id": "daytona", "kind": "cloud", "ready": false, "configured": false, "prepared": false },
                { "id": "e2b", "kind": "cloud", "ready": false, "configured": false, "prepared": false },
                { "id": "digitalocean", "kind": "cloud", "ready": false, "configured": false, "prepared": false },
                { "id": "docker:selfhost", "kind": "remoteDocker", "label": "selfhost", "description": "Your server over SSH", "ready": true }
            ],
            "checkedAt": "2026-10-01T00:00:00Z",
            "error": null,
        }),
    }
}

fn boxes() -> Value {
    json!({
        "boxes": [
            {
                "name": "gx-ghostex-a1b2c3",
                "agent": "codex",
                "provider": "docker",
                "state": "running",
                "webUrl": "http://127.0.0.1:32772",
                "projectId": "project-ghostex",
                "sessionId": "session-1",
                "sessionTitle": "Fix the login page"
            },
            { "name": "gx-remote1", "agent": "claude", "provider": "remote-docker", "state": "paused" }
        ]
    })
}

/// The scripted `/api/agentbox`; `None` never answers (the loading state).
pub(super) fn rpc(
    state: &str,
    path: &str,
    params: &Value,
) -> Option<Option<Result<Value, String>>> {
    if path == "/api/cloudBoxes" {
        return owns(state).then(|| match state {
            "cloud-boxes-error" => Some(Err(
                "gxserver does not know /api/cloudBoxes yet.".to_string()
            )),
            _ => Some(cloud_rpc(state, params)),
        });
    }
    if path != "/api/agentbox" {
        return None;
    }
    if state == "cloud-boxes-error" {
        return Some(Some(Err(
            "gxserver does not know /api/agentbox yet. Update Ghostex.".to_string(),
        )));
    }
    Some(match params["action"].as_str() {
        Some("status") if state == "cloud-boxes-loading" => None,
        Some("status") => Some(Ok(status(state))),
        Some("list") => Some(Ok(boxes())),
        Some("openTarget") => Some(Ok(json!({ "url": "http://127.0.0.1:32772" }))),
        Some("stop" | "destroy") => Some(Ok(json!({ "ok": true, "output": "" }))),
        _ => Some(Err("Unknown agentbox action.".to_string())),
    })
}

fn new_here(state: &str) -> bool {
    state == "cloud-boxes-not-connected"
}

fn cloud_providers(state: &str) -> Value {
    let off = |id: &str, label: &str, methods: Value| json!({ "id": id, "label": label, "state": "notConnected", "connectMethods": methods, "available": false });
    let (instabox, agent37) = if new_here(state) {
        (
            off("instabox", "Instabox", json!(["browser", "key"])),
            off("agent37", "Agent 37", json!(["key"])),
        )
    } else {
        let refused = state == "cloud-boxes-cap-reached";
        (
            json!({
                "id": "instabox", "label": "Instabox", "state": "connected",
                "connectMethods": ["browser", "key"], "available": true,
                "accountLabel": "Cake shop", "accountEmail": "you@example.com", "plan": "pro",
                "connectedAt": "2026-11-02T08:00:00Z"
            }),
            json!({
                "id": "agent37", "label": "Agent 37",
                "state": if refused { "expired" } else { "connected" },
                "connectMethods": ["key"], "available": !refused,
                "accountEmail": "you@example.com",
                "error": refused.then_some("Agent 37 refused the key."),
                "connectedAt": "2026-12-02T08:00:00Z"
            }),
        )
    };
    json!({ "providers": [
        instabox, agent37, off("boat", "Boat", json!(["browser", "key"])),
    ] })
}

fn cloud_spend(state: &str) -> Value {
    let (instabox, agent37, state_name) = match state {
        "cloud-boxes-cap-warning" => (42.0, 11.5, "warn"),
        "cloud-boxes-cap-reached" => (45.9, 14.3, "reached"),
        _ if new_here(state) => (0.0, 0.0, "ok"),
        _ => (24.1, 7.3, "ok"),
    };
    json!({
        "month": "2026-12",
        "providers": [
            { "provider": "instabox", "usd": instabox, "scope": "account", "readAt": "2026-12-28T09:00:00Z" },
            { "provider": "agent37", "usd": agent37, "scope": "account", "readAt": "2026-12-28T09:00:00Z" }
        ],
        "totalUsd": instabox + agent37,
        "capUsd": 60,
        "state": state_name
    })
}

fn daily_limit(state: &str) -> Value {
    match state {
        "cloud-boxes-day-reached" => {
            json!({ "limitUsd": 30, "keptUsd": 20, "todayUsd": 29.4 })
        }
        _ if new_here(state) => json!({ "limitUsd": 20, "keptUsd": 20, "todayUsd": 0 }),
        _ => json!({ "limitUsd": 20, "keptUsd": 20, "todayUsd": 1.9 }),
    }
}

/// An ISO-8601 time `minutes` from now.
fn in_minutes(minutes: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::minutes(minutes)).to_rfc3339()
}

fn chat_box(id: &str, provider: &str, state: &str, project: &str, title: &str, cost: f64) -> Value {
    json!({
        "boxId": id, "provider": provider, "providerBoxId": format!("m-{id}"),
        "name": format!("box-{}", &id[id.len() - 3..]), "state": state,
        "projectKey": format!("github.com/example/{project}"), "size": "4x8",
        "createdAt": in_minutes(-900), "lastActiveAt": in_minutes(-20),
        "costTotalUsd": cost, "costEstimated": true,
        "usdPerHour": if provider == "instabox" { 0.034 } else { 0.013 },
        "sessions": [{
            "projectId": "project-1", "sessionId": format!("session-{id}"),
            "title": title, "agentId": "claude", "lastActiveAt": in_minutes(-20)
        }]
    })
}

fn cloud_boxes(state: &str) -> Value {
    if new_here(state) {
        return json!({ "boxes": [], "machines": [] });
    }
    let mut idle = chat_box(
        "gx_aaaaaaaaa7qa",
        "instabox",
        "idle",
        "Cake shop",
        "Import old orders",
        0.12,
    );
    idle["idleStopsAt"] = json!(in_minutes(6));
    let mut stopped = chat_box(
        "gx_aaaaaaaaam3n",
        "agent37",
        "stopped",
        "Recipe blog",
        "Try the new menu",
        1.1,
    );
    stopped["hasUnpushedWork"] = json!(true);
    let mut boxes = vec![
        chat_box(
            "gx_aaaaaaaaac31",
            "instabox",
            "running",
            "Cake shop",
            "Redo the checkout page",
            0.41,
        ),
        idle,
        stopped,
    ];
    if state == "cloud-boxes-many" {
        for (n, title) in [
            "Sort the recipes by season",
            "A calmer start page with a much longer name than fits in one line of the list",
            "Fix the opening hours",
            "Print a shopping list",
            "Photos in two sizes",
            "Translate the menu",
            "Move the newsletter",
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("gx_bbbbbbbbbb{n}x");
            boxes.push(chat_box(
                &id,
                "agent37",
                "stopped",
                "Recipe blog",
                title,
                0.2,
            ));
        }
    }
    json!({ "boxes": boxes, "machines": [] })
}

fn run_boxes(state: &str) -> Value {
    if new_here(state) {
        return json!({ "boxes": [], "runs": [] });
    }
    let now = chrono::Utc::now().timestamp_millis();
    json!({ "runs": [], "boxes": [
        {
            "id": "run-1", "name": "main", "provider": "instabox",
            "label": "Instabox, 8 CPU · 16 GB", "usdPerHour": 0.068, "project": "Cake shop",
            "worktree": "/home/you/cake-shop", "state": "working", "todayUsd": 1.3,
            "runId": "r-1", "lastUsedMs": now
        },
        {
            "id": "run-2", "name": "main", "provider": "agent37",
            "label": "Agent 37, 4 CPU · 16 GB", "usdPerHour": 0.021, "project": "Recipe blog",
            "worktree": "/home/you/recipe-blog", "state": "asleep", "todayUsd": 0.6,
            "sleepsAtMs": now - 60_000, "lastUsedMs": now - 360_000
        }
    ] })
}

fn cloud_logins() -> Value {
    json!({ "logins": [
        { "accountId": "claude-1", "agent": "claude", "name": "Work", "state": "ready", "allowedAt": "2026-11-02T08:10:00Z", "endsAt": "2027-11-02T08:10:00Z" },
        { "accountId": "claude-2", "agent": "claude", "name": "Personal", "state": "notAllowed" },
        { "accountId": "codex-1", "agent": "codex", "name": "ChatGPT Pro", "state": "notAllowed" }
    ] })
}

/// The list of packages/gx-cloud (`prices::price_list`) as it was on 26 December 2026.
fn prices() -> Value {
    let size = |cpu: u64, gb: u64, usd: f64, heavy: Option<u8>, needs: Option<&str>| {
        json!({
            "id": format!("{cpu}x{gb}"), "vcpus": cpu, "memMib": gb * 1024,
            "label": format!("{cpu} CPU · {gb} GB"), "usdPerHour": usd,
            "heavyWork": heavy, "needs": needs
        })
    };
    json!([
        {
            "provider": "instabox", "asOf": "2026-12-26", "url": "https://instabox.sh/pricing",
            "plan": "Paid from a plan of $20 a month or more, all of it usable as hours.",
            "free": "Free plan: one 4 CPU · 8 GB box with limited use a month; new accounts add a card.",
            "sizes": [size(4, 8, 0.034, None, None), size(8, 16, 0.068, Some(1), Some("$20 plan"))]
        },
        {
            "provider": "boat", "asOf": "2026-12-26", "url": "https://docs.boat.dev/pricing",
            "plan": "Paid from a plan of $20 a month or more, all of it usable as hours.",
            "free": "Free for 7 days with a card: 25 hours, up to 4 CPU · 8 GB.",
            "sizes": [
                size(2, 4, 0.018, None, None), size(4, 8, 0.036, None, None),
                size(8, 16, 0.072, Some(1), Some("$100 plan")),
                size(16, 32, 0.2, None, Some("$250 plan"))
            ]
        },
        {
            "provider": "agent37", "asOf": "2026-12-26", "url": "https://www.agent37.com/pricing",
            "plan": "No plan. Disk is $0.08 per GB a month until the box is deleted.",
            "free": "$5 free once you add a card, which isn't charged: about a month of its smallest box.",
            "sizes": [
                size(2, 4, 0.0065, None, None), size(4, 8, 0.013, None, None),
                size(4, 16, 0.021, None, None), size(4, 32, 0.038, None, None),
                size(8, 32, 0.099, Some(1), None)
            ]
        }
    ])
}

/// `services::all` of packages/gx-cloud, with one line behind each (i).
fn about_services() -> Value {
    let service = |id: &str, offer: &str, price: &str, of: &str| {
        json!({
            "provider": id, "offer": offer, "price": price, "priceOf": of,
            "lines": ["What is special about it, in a few short lines."]
        })
    };
    json!([
        service(
            "instabox",
            "Free plan with one box and a card, which isn't charged. Then from $20 a month.",
            "$0.034 an hour",
            "4 CPU · 8 GB"
        ),
        service(
            "boat",
            "Free for 7 days with a card. Then from $20 a month.",
            "$0.036 an hour",
            "4 CPU · 8 GB"
        ),
        service(
            "agent37",
            "$5 free with a card, which isn't charged. No plan needed.",
            "$0.013 an hour",
            "4 CPU · 8 GB, cheapest"
        ),
        service(
            "agentbox",
            "Free tool for your own server or five more clouds.",
            "from €0.014 an hour",
            "4 CPU · 8 GB at Hetzner"
        ),
    ])
}

/// The scripted `/api/cloudBoxes`.
fn cloud_rpc(state: &str, params: &Value) -> Result<Value, String> {
    match params["action"].as_str() {
        Some("providers") => Ok(cloud_providers(state)),
        Some("sizes") => Ok(json!({
            "sizes": [],
            "prices": prices(),
            "about": about_services(),
        })),
        Some("runLimit") => Ok(daily_limit(state)),
        Some("runs") => Ok(run_boxes(state)),
        Some("runStop" | "runDrop") => Ok(json!({})),
        Some("spend") => Ok(cloud_spend(state)),
        Some("list") => Ok(cloud_boxes(state)),
        Some("agentLogins") => Ok(cloud_logins()),
        Some("setAgentLogin") => Ok(cloud_logins()),
        Some("delete") if params["force"] != true => {
            Err("box-7qa has unpushed work: push it, or delete anyway.".to_string())
        }
        Some("connect") => Ok(json!({
            "provider": params["provider"], "state": "connecting", "connectId": "c-1",
            "authUrl": "https://boat.dev/claim", "userCode": "482 193", "browserOpened": true
        })),
        Some("connectStatus") => Ok(json!({
            "provider": params["provider"], "state": "connecting", "connectId": "c-1",
            "authUrl": "https://boat.dev/claim", "userCode": "482 193", "browserOpened": true
        })),
        _ => Err("Not in this preview.".to_string()),
    }
}
