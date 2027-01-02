//! Coordinator Control panel preview (`GHOSTEX_NATIVE_MODAL_DEMO=coordinator-control`).
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`), each a page of the panel:
//! - `overview` (default): a suggestion, goal and instructions, the latest changes.
//! - `models` (also `thread-models`), `memory`, `playbook`.
//! - `new`: the Overview of a coordinator that isn't started yet.

use super::coordinator_control::{ControlPanel, PanelHeading, PanelPage};
use super::settings_modal::{SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH};
use gpui::{App, AppContext as _};
use serde_json::{Value, json};
use std::{rc::Rc, sync::Mutex};

/// A saved model.
pub(crate) fn pick(model: &str, label: &str, effort: &str) -> Value {
    json!({
        "agent": "claude",
        "agentLabel": "Claude CLI",
        "model": model,
        "modelLabel": label,
        "effort": effort.to_lowercase(),
        "effortLabel": effort,
    })
}

fn codex(label: &str, effort: &str) -> Value {
    let mut row = pick(&label.to_lowercase().replace(' ', "-"), label, effort);
    row["agent"] = json!("codex");
    row["agentLabel"] = json!("Codex CLI");
    row
}

/// The kinds of work of Settings > Coordinators: the fixed ones and two own ones.
pub(crate) fn kinds() -> Value {
    json!([
        {
            "id": "large",
            "name": "Large and complex work",
            "models": [pick("opus", "Opus 5.6", "High"), codex("GPT 6.2 Sol", "High"), pick("fable", "Fable 5.2", "High")],
        },
        { "id": "hard", "name": "Hard, focused work", "models": [pick("opus", "Opus 5.6", "Medium")] },
        {
            "id": "simple",
            "name": "Simple work",
            "models": [pick("sonnet", "Sonnet 5.6", "Low"), codex("GPT 6.2 Sol", "Low")],
            "mostLeft": true,
        },
        {
            "id": "kind-writing",
            "name": "Writing",
            "when": "Articles, product texts and emails",
            "models": [pick("fable", "Fable 5.2", "High"), codex("GPT 6.2 Sol", "High")],
        },
        {
            "id": "kind-review",
            "name": "Review",
            "when": "Checking work that is finished",
            "models": [codex("GPT 6.2 Sol", "High"), pick("sonnet", "Sonnet 5.6", "High")],
            "otherProvider": true,
            "computer": "auto",
        },
    ])
}

/// Opus has no room for two days.
pub(crate) fn no_room() -> Value {
    json!([{
        "agent": "claude",
        "model": "opus",
        "until": (chrono::Utc::now() + chrono::Duration::hours(50)).to_rfc3339(),
        "signedOut": false,
    }])
}

pub(crate) fn demo_read_payload() -> Value {
    let today = chrono::Local::now().date_naive();
    let at = |hour: u32, minute: u32| {
        use chrono::TimeZone as _;
        today
            .and_hms_opt(hour, minute, 0)
            .and_then(|at| chrono::Local.from_local_datetime(&at).earliest())
            .map(|at| at.to_rfc3339())
            .unwrap_or_default()
    };
    let draft = json!({
        "config": {
            "mode": "",
            "customPrompt": null,
            "extraRules": null,
            "workerRules": null,
            "sections": { "asking": "Ask one thing at a time, with the answer you would pick first." },
            "profile": "",
            "work": [
                { "id": "hard", "models": [codex("GPT 6.2 Sol", "High"), pick("opus", "Opus 5.6", "Medium")] },
                {
                    "id": "kind-photos",
                    "name": "Product photos",
                    "when": "Cutting out and naming photos of the shop",
                    "models": [pick("sonnet", "Sonnet 5.6", "Medium")],
                    "only": true,
                },
            ],
            "lowUsage": { "choice": "ask" },
            "computerRules": {},
            "stepLines": false,
        },
        "goal": "Open the new shop page by Friday, with the spring collection on it.",
        "instructions": "Branch from main. Keep the old page online until the new one is approved.",
        "firstRequest": "",
        "sharedMemory": ["Deploys go out on Tuesdays."],
        "sharedStandingRules": [{
            "id": "PSR1",
            "when": "always",
            "text": "Check phone width before showing a screen.",
            "confirmed": true,
        }],
        "memory": ["The test sign-in is in the readme."],
        "standingRules": [
            {
                "id": "SR1",
                "when": "after-merge",
                "text": "Rebuild the preview site and send me its link.",
                "confirmed": true,
            },
            {
                "id": "SR2",
                "when": "before-done",
                "text": "Compare the page with the photo list.",
                "confirmed": false,
                "confirmTag": "Q14",
            },
        ],
    });
    let change = |number: u64, by: &str, at: String, text: &str, page: &str| {
        json!({
            "number": number,
            "by": by,
            "at": at,
            "text": text,
            "page": page,
            "canUndo": true,
            "suggested": false,
        })
    };
    let mut undone = change(
        2,
        "coordinator",
        at(8, 40),
        "Check reply length turned off",
        "playbook",
    );
    undone["undoneAt"] = json!(at(8, 52));
    undone["canUndo"] = json!(false);
    json!({
        "revision": "demo-rev-1",
        "stamp": "demo-1",
        "draft": draft,
        "history": [
            change(4, "coordinator", at(14, 5), "Product photos starts with Sonnet 5.6 \u{b7} Medium", "models"),
            change(3, "you", at(9, 12), "Updates in the chat turned off", "playbook"),
            undone,
            change(1, "you", at(8, 30), "Goal changed", "overview"),
        ],
        "pending": {
            "id": "demo-suggestion",
            "revision": "demo-rev-1",
            "draft": draft,
            "changes": [{
                "text": "Extra rules added",
                "page": "playbook",
                "words": "Finished photos go straight to the shop's folder.",
            }],
        },
        "computers": {
            "host": "S1a",
            "main": "S1a",
            "rows": [
                { "id": "S1a", "name": "Studio", "available": true },
                { "id": "S2b", "name": "Attic box", "available": true },
            ]
        },
        "computerRules": [
            { "name": "Studio", "serverId": "S1a", "rule": "always", "local": true, "offline": false },
            { "name": "Attic box", "serverId": "S2b", "rule": "away", "local": false, "offline": false },
        ],
        "shared": {
            "allKinds": kinds(),
            "carryOn": true,
            "lowUsage": { "choice": "switch", "otherAgent": "codex" },
        },
        "noRoom": no_room(),
        "profiles": { "Website work": { "stepLines": false } },
        "defaults": {
            "mode": "ghostex",
            "sections": [
                { "id": "start", "label": "Start & context", "body": "Read the project first." },
                { "id": "threads", "label": "Starting threads", "body": "One thread for each task." },
                { "id": "automatic", "label": "Automatic handling", "body": "Nudge a quiet thread once." },
                { "id": "wake", "label": "When you wake up", "body": "Look at the board first." },
                { "id": "asking", "label": "Asking, memory & safety", "body": "Ask only what the user has to decide." },
            ],
            "extraRules": "",
            "workerRules": "Say what you tested, and what you didn't.",
            "customPrompt": "",
            "workItems": true,
            "inboxAndPages": true,
            "autoHeal": true,
            "reminders": true,
            "replyLengthCheck": true,
            "blockSubagents": true,
            "stepLines": true,
            "continueWorkers": true,
            "closeFinished": true,
        },
        "agents": [
            { "agentId": "claude", "name": "Claude CLI", "icon": "claude", "models": [] },
            { "agentId": "codex", "name": "Codex CLI", "icon": "codex", "models": [] },
        ],
        "changes": [],
    })
}

/// The same for a coordinator that isn't started yet: nothing of its own, all from Settings.
fn new_coordinator() -> Value {
    let mut data = demo_read_payload();
    let draft = &mut data["draft"];
    for key in ["goal", "instructions", "firstRequest"] {
        draft[key] = json!("");
    }
    for key in ["memory", "standingRules"] {
        draft[key] = json!([]);
    }
    draft["config"] = json!({ "mode": "", "sections": {}, "work": [], "computerRules": {} });
    for key in ["pending", "history", "stamp", "changes"] {
        data[key] = Value::Null;
    }
    data
}

/// The demo's gxserver: it keeps what is saved until the window closes.
pub(crate) fn answer(asked: &Value) -> Value {
    static SAVED: Mutex<Option<Value>> = Mutex::new(None);
    if asked["sessionId"] == "" {
        return match asked["op"].as_str() {
            Some("validate") => json!({ "draft": asked["draft"] }),
            _ => new_coordinator(),
        };
    }
    let mut saved = SAVED.lock().unwrap_or_else(|held| held.into_inner());
    let data = saved.get_or_insert_with(demo_read_payload);
    let next = data["history"].as_array().map_or(0, Vec::len) + 1;
    match asked["op"].as_str() {
        Some("save") => {
            data["draft"] = asked["draft"].clone();
            if asked["proposalId"].is_string() {
                data["pending"] = json!({});
            }
            if let Some(history) = data["history"].as_array_mut() {
                let change = json!({
                    "number": next,
                    "by": "you",
                    "at": chrono::Local::now().to_rfc3339(),
                    "text": "Control panel changed",
                    "page": "overview",
                    "canUndo": true,
                });
                history.insert(0, change);
            }
        }
        Some("undo") => {
            let change = (data["history"].as_array_mut().into_iter().flatten())
                .find(|change| change["number"] == asked["number"]);
            if let Some(change) = change {
                change["undoneAt"] = json!(chrono::Local::now().to_rfc3339());
            }
        }
        Some("dismiss") => data["pending"] = json!({}),
        Some("preview") => {
            return json!({
                "guide": "# Ghostex's playbook\n\nRead the project first. One thread for each task.",
                "worker": "Say what you tested, and what you didn't.",
            });
        }
        Some("saveProfile") => {
            let name = asked["name"].as_str().unwrap_or_default();
            data["profiles"][name] = asked["draft"]["config"].clone();
        }
        _ => return data.clone(),
    }
    let count = data["stamp"].as_str().map_or(0, str::len) + next;
    data["stamp"] = json!(format!("demo-{count}"));
    data["revision"] = json!(format!("demo-rev-{count}"));
    data.clone()
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let palette = demo.palette;
    let new = demo.state == "new";
    let page = PanelPage::named(match demo.state.as_str() {
        "thread-models" => "models",
        state => state,
    });
    let known = if new {
        new_coordinator()
    } else {
        demo_read_payload()
    };
    let _ = super::open_modal_window(
        SETTINGS_MODAL_WIDTH,
        SETTINGS_MODAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                ControlPanel::new(
                    palette,
                    Rc::new(|_, cx| cx.quit()),
                    None,
                    json!({ "projectId": "Ptest", "sessionId": if new { "" } else { "Gcoord" } }),
                    PanelHeading {
                        name: if new { "" } else { "Shop coordinator" }.into(),
                        project: "corner-shop".into(),
                        page,
                    },
                    None,
                    Some(known),
                    None,
                    window,
                    cx,
                )
            })
        },
        cx,
    );
}
