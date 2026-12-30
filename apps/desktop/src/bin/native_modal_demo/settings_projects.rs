//! Preview fixtures for the Projects Settings page: made-up projects, a scripted gxserver for the
//! Linear keys, setup files and cloud boxes, and the messages that save a project's own values.
//!
//! States: `projects` (the list: Ghostex with a worktree and changes of its own, four others),
//! `projects-find` ("infra" typed in Find), `projects-many` (forty projects), `projects-one` (a
//! single project with nothing set), `projects-empty`, `projects-shared-open` (the For every
//! project fold open), `projects-project` (Ghostex's page), `projects-one-change` (its Linear view
//! alone), `projects-same` (Customer Web, all shared), `projects-edit` (a command being changed),
//! `projects-file` (a trusted `.cursor/worktrees.json`), `projects-file-untrusted`,
//! `projects-wrong` (its cloud service isn't connected), `projects-offline` (no gxserver) and
//! `projects-search` (a search, `GHOSTEX_NATIVE_MODAL_DEMO_QUERY` for another than "docs folder").
use serde_json::{Map, Value, json};

pub(super) fn owns(state: &str) -> bool {
    state == "projects"
        || (state.starts_with("projects-") && !state.starts_with("projects-work-mode"))
}

pub(super) fn gxserver_rpc_available(state: &str) -> bool {
    state != "projects-offline"
}

pub(super) fn open_message(state: &str) -> Option<Value> {
    if !owns(state) {
        return None;
    }
    let mut message = json!({ "initialTab": "projects", "initialProjectId": "project-ghostex" });
    if state == "projects-search" {
        message["initialSearchQuery"] = json!(
            std::env::var("GHOSTEX_NATIVE_MODAL_DEMO_QUERY")
                .ok()
                .filter(|query| !query.trim().is_empty())
                .unwrap_or_else(|| "docs folder".to_string())
        );
    }
    Some(message)
}

/// Whether the state starts with nothing set anywhere.
fn bare(state: &str) -> bool {
    matches!(state, "projects-one" | "projects-empty")
}

pub(super) fn story_settings(state: &str, settings: &mut Map<String, Value>) {
    if !owns(state) || bare(state) {
        return;
    }
    settings.insert("globalWorktreeCommand".into(), json!("pnpm install"));
    settings.insert("globalDocsDirectory".into(), json!("~/Documents/notes"));
    settings.insert("globalWorktreesFolder".into(), json!("/data/worktrees"));
    settings.insert("defaultProjectsFolder".into(), json!("~/dev"));
    settings.insert(
        "customViews".into(),
        json!([
            {
                "availability": "matching",
                "enabled": true,
                "id": "custom-linear",
                "name": "Linear",
                "projectBindings": { "project-ghostex": { "url": "https://linear.app/ghostex/project/app" } },
                "source": { "command": "", "cwd": ".", "destination": "project", "discovery": "command", "entry": "index.html", "kind": "website", "readinessUrl": "", "reportDirectory": "", "timeoutSeconds": 60 },
                "url": ""
            },
            {
                "availability": "matching",
                "enabled": true,
                "id": "custom-storybook",
                "name": "Components",
                "source": { "command": "", "cwd": ".", "destination": "fixed", "discovery": "storybook", "entry": "index.html", "kind": "dev-server", "readinessUrl": "", "reportDirectory": "", "timeoutSeconds": 60 },
                "url": ""
            },
            {
                "availability": "selected",
                "enabled": true,
                "id": "custom-report",
                "name": "Coverage",
                "projectIds": [],
                "source": { "command": "bun run coverage", "cwd": "packages/app", "destination": "fixed", "discovery": "command", "entry": "index.html", "kind": "report", "readinessUrl": "", "reportDirectory": "coverage", "timeoutSeconds": 60 },
                "url": ""
            }
        ]),
    );
}

/// A project icon as the sidebar gets it: a data URL (a filled rounded square with a bolt).
const GHOSTEX_ICON: &str = "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAzMiAzMiI+PHJlY3Qgd2lkdGg9IjMyIiBoZWlnaHQ9IjMyIiByeD0iOCIgZmlsbD0iI2Y1YTUyNCIvPjxwYXRoIGQ9Ik0xOCA1TDggMThoN2wtMSA5IDEwLTEzaC03bDEtOXoiIGZpbGw9IiMxYTFhMWEiLz48L3N2Zz4=";

/// `hud.projectSettingsProjects` in `state`.
pub(super) fn projects(state: &str) -> Value {
    let ghostex_command = if matches!(
        state,
        "projects-one-change" | "projects-file" | "projects-file-untrusted"
    ) {
        ""
    } else {
        "bun install"
    };
    let mut projects = match state {
        "projects-empty" => Vec::new(),
        "projects-one" => vec![
            json!({ "name": "Harbour Shop", "path": "/home/you/dev/harbour-shop", "projectId": "project-ghostex" }),
        ],
        _ => vec![
            json!({ "name": "Infra Control Plane", "path": "/home/you/dev/platform/infra-control-plane", "projectId": "project-infra", "worktreeCommand": "pnpm install --frozen-lockfile" }),
            json!({ "iconDataUrl": GHOSTEX_ICON, "name": "Ghostex", "path": "/home/you/dev/ghostex", "projectId": "project-ghostex", "worktreeCommand": ghostex_command, "workspaceId": "work", "cloudBox": { "provider": "instabox", "size": "8x16", "snapshotId": "gx_ready" } }),
            json!({ "name": "Customer Web", "path": "/home/you/dev/products/customer-web", "projectId": "project-web" }),
            json!({ "name": "Operations Dashboard", "path": "/home/you/dev/internal/operations-dashboard", "projectId": "project-ops", "worktreeCommand": "bun run setup", "docsDirectory": "~/Documents/ops" }),
            json!({ "name": "Tiny Boats", "path": "/home/you/dev/tiny-boats", "projectId": "project-boats" }),
            json!({ "name": "Ghostex-settings-fold", "path": "/home/you/dev/Ghostex-settings-fold", "projectId": "project-ghostex-fold", "worktreeParentProjectId": "project-ghostex" }),
        ],
    };
    // Every real computer has it; the page leaves it out.
    projects.push(json!({ "name": "No project", "path": "/home/you/.local/state/ghostex/no-project", "projectId": "project-none", "ghostexOwn": true }));
    if state == "projects-many" {
        projects.extend((1..=5).map(|number| {
            json!({ "name": format!("Ghostex-inbox-{number}"), "path": format!("/home/you/dev/Ghostex-inbox-{number}"), "projectId": format!("project-inbox-{number}"), "worktreeParentProjectId": "project-ghostex" })
        }));
        projects.extend((1..=35).map(|number| {
            json!({ "name": format!("Sample App {number}"), "path": format!("/home/you/dev/samples/app-{number}"), "projectId": format!("project-sample-{number}") })
        }));
    }
    Value::Array(projects)
}

/// The scripted gxserver of the page.
pub(super) fn rpc(state: &str, path: &str, params: &Value) -> Option<Result<Value, String>> {
    if !owns(state) {
        return None;
    }
    let answer = match path {
        "/api/readWorkModeStatus" if bare(state) => {
            json!({ "linearKeys": { "shared": false, "workspaces": [], "projectOverrides": [] } })
        }
        "/api/readWorkModeStatus" => {
            json!({ "linearKeys": { "shared": true, "workspaces": ["work"], "projectOverrides": [] } })
        }
        "/api/readWorkspaces" => json!({ "sidebarWorkspaces": {
            "order": ["work", "personal"],
            "workspaces": {
                "work": { "workspaceId": "work", "name": "Work" },
                "personal": { "workspaceId": "personal", "name": "Personal" }
            }
        } }),
        "/api/projectLeads" if params["op"] == "set" && params["on"] == true => {
            json!({ "projectIds": [params["projectId"]] })
        }
        "/api/projectLeads" => json!({ "projectIds": [] }),
        "/api/setLinearApiKey" => json!({
            "configured": true,
            "account": { "name": "Sam Rivers", "organization": "Harbour" },
        }),
        "/api/projectFile" => {
            let file = matches!(state, "projects-file" | "projects-file-untrusted")
                && params["projectId"] == "project-ghostex";
            json!({
                "projectId": params["projectId"],
                "file": file.then(|| json!({
                    "name": ".cursor/worktrees.json",
                    "setup": ["pnpm install --frozen-lockfile", "cp ../ghostex/.env .env"],
                    "cleanup": []
                })),
                "trusted": state == "projects-file",
            })
        }
        "/api/cloudBoxes" => return Some(cloud_boxes(state, params)),
        _ => return None,
    };
    Some(Ok(answer))
}

fn cloud_boxes(state: &str, params: &Value) -> Result<Value, String> {
    let connected = !bare(state) && state != "projects-wrong";
    Ok(match params["action"].as_str() {
        Some("projectSettings") if bare(state) => {
            json!({ "projectId": params["projectId"], "settings": {}, "envFiles": [] })
        }
        Some("projectSettings") => json!({
            "projectId": params["projectId"],
            "settings": params.get("settings").filter(|settings| settings.is_object()).cloned().unwrap_or_else(|| json!({
                "provider": "instabox",
                "size": "8x16",
                "snapshotId": "gx_ready",
                "secrets": { "files": [".env", ".env.local"], "vars": ["DATABASE_URL", "STRIPE_KEY"] }
            })),
            "envFiles": [".env", ".env.local", ".env.test"]
        }),
        Some("providers") => json!({ "providers": [
            { "id": "instabox", "label": "Instabox", "state": if connected { "connected" } else { "notConnected" }, "connectMethods": [], "available": connected }
        ] }),
        Some("sizes") => json!({ "sizes": [
            { "id": "4x8", "provider": "instabox", "vcpus": 4, "memMib": 8192, "label": "4 CPU · 8 GB", "usdPerHour": 0.16, "isDefault": true },
            { "id": "8x16", "provider": "instabox", "vcpus": 8, "memMib": 16384, "label": "8 CPU · 16 GB", "usdPerHour": 0.32 }
        ] }),
        Some("snapshots") if bare(state) => json!({ "snapshots": [] }),
        Some("snapshots") => json!({ "snapshots": [
            { "snapshotId": "gx_ready", "provider": "instabox", "projectKey": "ghostex", "name": "ready-to-run", "isDefault": true, "status": "ready", "baseBranch": "main", "createdAt": "2026-12-21T09:00:00Z" },
            { "snapshotId": "gx_before", "provider": "instabox", "projectKey": "ghostex", "name": "Previous", "isDefault": false, "status": "ready", "baseBranch": "main", "createdAt": "2026-12-14T09:00:00Z", "expiresAt": "2027-01-04T09:00:00Z" }
        ] }),
        Some("list" | "runs") => json!({ "boxes": [] }),
        Some("agentLogins") => json!({ "logins": [] }),
        _ => return Err("Not in this preview.".to_string()),
    })
}
