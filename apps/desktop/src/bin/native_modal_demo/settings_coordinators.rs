//! Settings > Coordinators in the preview binary: with `GHOSTEX_NATIVE_MODAL_DEMO_COORDINATORS_ENV`
//! set to a test server's env.sh, the page's calls (the shared setup, its Thread models pickers,
//! Tell it to re-read, the playbook) go to that test gxserver, so the page shows a real server's coordinators.
//! Without one [`made_up`] answers it, and Settings > Autopilot (`page-autopilot`) too.
use serde_json::{Value, json};

const COORDINATORS_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_COORDINATORS_ENV";
const PATHS: [&str; 8] = [
    "/api/readCoordinatorSettings",
    "/api/readCoordinatorShape",
    "/api/setCoordinatorSettings",
    "/api/coordinatorWorkMenu",
    "/api/tellCoordinatorReread",
    "/api/readCoordinatorPlaybook",
    "/api/setCoordinatorPlaybook",
    "/api/readCoordinatorGuide",
];

pub(super) fn forwards(path: &str) -> bool {
    PATHS.contains(&path) && std::env::var(COORDINATORS_ENV).is_ok()
}

/// With `GHOSTEX_NATIVE_MODAL_DEMO_INTEGRATIONS_ENV` set to a test server's env.sh, Settings >
/// Integrations reads that server's skills and the agents that can see each one, and Fix links
/// them there (`/api/machineIntegrations`).
const INTEGRATIONS_ENV: &str = "GHOSTEX_NATIVE_MODAL_DEMO_INTEGRATIONS_ENV";

pub(super) fn forwards_integrations(path: &str) -> bool {
    path == "/api/machineIntegrations" && std::env::var(INTEGRATIONS_ENV).is_ok()
}

/// `/api/machineIntegrations` on that test gxserver; blocks, so call it off the main thread.
pub(super) fn forward_integrations(params: &Value) -> Result<Value, String> {
    super::settings_themes::forward_with(INTEGRATIONS_ENV, "/api/machineIntegrations", params)
}

/// `path` on the test gxserver; blocks, so call it off the main thread.
pub(super) fn forward(path: &str, params: &Value) -> Result<Value, String> {
    super::settings_themes::forward_with(COORDINATORS_ENV, path, params)
}

/// The made-up answers of Settings > Coordinators and Settings > Autopilot; `None` for other calls.
pub(super) fn made_up(path: &str, params: &Value) -> Option<Value> {
    let pick = |model: &str, label: &str, effort: &str| {
        json!({
            "agent": "claude",
            "agentLabel": "Claude CLI",
            "model": model,
            "modelLabel": label,
            "effort": effort.to_lowercase(),
            "effortLabel": effort,
        })
    };
    let codex = |label: &str, effort: &str| {
        let mut row = pick(&label.to_lowercase().replace(' ', "-"), label, effort);
        row["agent"] = json!("codex");
        row["agentLabel"] = json!("Codex CLI");
        row
    };
    Some(match path {
        "/api/readCoordinatorShape" => {
            json!({ "computers": 2, "waitsForAway": true, "switchesAgent": true })
        }
        "/api/readCoordinatorSettings" => json!({
            "setup": {
                "work": {
                    "large": pick("opus", "Opus 5.6", "High"),
                    "hard": pick("opus", "Opus 5.6", "Medium"),
                    "simple": pick("sonnet", "Sonnet 5.6", "Low"),
                },
                "then": {
                    "large": [codex("GPT 6.2 Sol", "High"), pick("fable", "Fable 5.2", "High")],
                    "hard": [codex("GPT 6.2 Sol", "Medium")],
                    "simple": [],
                },
                "lowUsage": { "choice": "switch", "otherAgent": "codex" },
            },
            "agents": [
                { "agentId": "claude", "name": "Claude CLI", "icon": "claude", "models": [] },
                { "agentId": "codex", "name": "Codex CLI", "icon": "codex", "models": [] },
            ],
            "computers": [
                { "name": "Studio", "local": true, "serverId": "S1a", "allowed": true, "rule": "always" },
                { "name": "Attic box", "local": false, "serverId": "S2b", "allowed": true, "rule": "away" },
            ],
            "awayAfterMinutes": 15,
            "keepFree": { "memoryGb": 2, "storageGb": 10 },
            "coordinators": [],
            "flowPageSeen": true,
            "noRoom": [{
                "agent": "claude",
                "model": "opus",
                "until": (chrono::Utc::now() + chrono::Duration::hours(50)).to_rfc3339(),
                "signedOut": false,
            }],
        }),
        "/api/autopilot" if params["op"] == "read" => json!({
            "config": {
                "enabled": true,
                "enabledAt": "2026-12-29T21:40:00Z",
                "scope": "projects",
                "tier": "decide",
                "limits": {},
                "answerQuestions": true,
                "answerAfterMinutes": 10,
                "answerApprovals": true,
                "allowedFolders": [],
                "sweepSeconds": 180,
                "checkupMinutes": 0,
            },
            "projects": [
                { "projectId": "a", "name": "Harbour Shop", "path": "/home/mo/harbour-shop", "in": true },
                { "projectId": "b", "name": "Tiny Boats", "path": "/home/mo/tiny-boats", "in": false },
            ],
            "sessions": [
                { "projectId": "b", "sessionId": "s1", "title": "Paint the hull", "project": "Tiny Boats", "on": true },
            ],
            "summary": {
                "actions": 14,
                "keptMoving": 5,
                "parkedCount": 1,
                "failed": 0,
                "parked": [{
                    "title": "Fix the checkout",
                    "project": "Harbour Shop",
                    "note": "It asks which payment service to use",
                    "at": "2026-12-30T04:12:00Z",
                }],
            },
            "log": [{
                "title": "Fix the checkout",
                "project": "Harbour Shop",
                "outcome": "parked",
                "at": "2026-12-30T04:12:00Z",
            }],
            "watching": { "covered": 3 },
            "supervisor": {
                "agent": "claude",
                "label": "Claude, Opus 5.6",
                "wakes": 2,
                "lastWakeAt": "2026-12-30T03:50:00Z",
                "waiting": 0,
                "projectId": "autopilot",
                "sessionId": "supervisor",
                "notesDir": "/home/mo/.ghostex/autopilot/notes",
            },
            "supervisorLabels": {
                "supervisor": pick("opus", "Opus 5.6", "Medium"),
                "fallback": null,
            },
        }),
        _ => return None,
    })
}
