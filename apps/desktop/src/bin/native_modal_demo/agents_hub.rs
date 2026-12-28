//! Agents Hub preview: the library on gxserver answers dumped from a test server
//! (agents_hub_fixture/library.json, `/api/readAgentsHub`, and library-skill.json,
//! `/api/readAgentsHubSkill`), and Sharing between agents on the Agent Sync report and plan of
//! packages/core-ui/agents-hub-sync/agent-sync-fixture.ts (deleted 2026-10-01).
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`): `home` (default), `search` (Home filtered by
//! "aws"), `allskills`, `skill` (aws-iam's page), `skill:<name>`, `varies` (a skill whose agents
//! differ), `file` (the project's AGENTS.md), `dirty` (an unsaved edit), `conflict` (a save that
//! found the file changed), `folders`, `builtin`, `builtinskill` (one
//! of them open to read), `builtinmissing` (its text is gone), `builtinback` (Escape from it), `hooks`, `commands`, `settings`, `fixclaude`,
//! `compare`, `remove`, `unsaved`, `add` (Add skill's search with results), `addlink`,
//! `addwrite`, `addreview`, `loading` (no answer yet), `error` (gxserver refused), `empty` (a
//! computer with nothing set up), `wrap` (the file view with wrapping on), and the Sharing between
//! agents states: `sync` (overview), `syncfix` (a fix row open), `syncdetail` (Kiro CLI),
//! `syncnotinstalled`, `syncplan` (the plan sheet), `syncplanempty`, `syncresult` (the sheet after
//! an apply with a failure), `syncsynced`, `syncloading`, `syncerror`, `syncprofiles`,
//! `syncagent:<id>`. The `key*` states drive the keyboard contract through
//! `Window::dispatch_keystroke` and log the outcome: `keysave` edits the file and presses
//! Cmd/Ctrl+S, `keyescape` goes back from a skill's page, `keyclose` closes from Home.
use super::agents_hub_modal::*;
use gpui::{App, AppContext as _, Entity, WindowHandle};
use gpui_component::Root;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

type Slot = Rc<RefCell<Option<(WindowHandle<Root>, Entity<GpuiAgentsHubModalWindow>)>>>;

/// The library answer, with the hooks, commands and a differing copy the dump didn't have.
fn library(state: &str) -> Value {
    if state == "empty" {
        return json!({
            "generatedAt": "2026-12-21T09:00:00.000Z",
            "agents": [
                { "id": "claude", "syncId": "claude-code", "name": "Claude", "icon": "claude", "canTurnOff": true },
                { "id": "codex", "syncId": "codex", "name": "Codex", "icon": "codex", "canTurnOff": true },
            ],
            "instructions": { "everyProject": { "path": "/home/me/.agents/main.md", "exists": false } },
            "skills": [],
        });
    }
    let mut library: Value = serde_json::from_str(include_str!("agents_hub_fixture/library.json"))
        .expect("the Agents Hub library fixture");
    library["hooks"] = json!({
        "yours": [
            { "agentId": "claude", "event": "PreToolUse", "command": "bun scripts/check-secrets.ts", "path": "/home/me/.claude/settings.json" },
            { "agentId": "codex", "event": "Stop", "command": "say done", "path": "/home/me/.codex/config.toml" },
        ],
        "ghostex": [
            { "agentId": "claude", "state": "installed", "paths": ["/home/me/.claude/settings.json"] },
            { "agentId": "codex", "state": "outdated", "paths": ["/home/me/.codex/hooks.json"] },
        ],
    });
    library["commands"] = json!([
        { "agentId": "claude", "name": "code-reviewer", "kind": "subagent", "path": "/home/me/.claude/agents/code-reviewer.md", "scope": "user" },
        { "agentId": "claude", "name": "release-notes", "kind": "command", "path": "/home/me/dev/my-app/.claude/commands/release-notes.md", "scope": "project" },
    ]);
    if let Some(skill) = library["skills"]
        .as_array_mut()
        .and_then(|skills| skills.iter_mut().find(|skill| skill["name"] == "aws-iam"))
    {
        if let Some(row) = skill["agents"]
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["agentId"] == "claude"))
        {
            row["differs"] = json!(true);
        }
        if state == "varies" {
            skill["mode"] = json!("varies");
            if let Some(row) = skill["agents"]
                .as_array_mut()
                .and_then(|rows| rows.get_mut(1))
            {
                row["mode"] = json!("typed");
            }
        }
    }
    library
}

fn skill_detail(name: &str, state: &str) -> Value {
    let library = library(state);
    let mut detail: Value =
        serde_json::from_str(include_str!("agents_hub_fixture/library-skill.json"))
            .expect("the Agents Hub skill fixture");
    let skill = library["skills"]
        .as_array()
        .and_then(|skills| skills.iter().find(|skill| skill["name"] == name))
        .cloned()
        .unwrap_or_default();
    if detail["skill"]["name"] != name {
        let file = skill["skillFile"].as_str().unwrap_or_default().to_string();
        detail["folder"] = json!(file.trim_end_matches("/SKILL.md"));
        detail["files"] =
            json!([{ "path": file, "relative": "SKILL.md", "modifiedMs": 1766300000000u64 }]);
    }
    detail["skill"] = skill;
    detail
}

fn file_body(path: &str) -> String {
    if path.ends_with("imagegen/SKILL.md") {
        return include_str!("agents_hub_fixture/built-in-skill.md").to_string();
    }
    if path.ends_with("SKILL.md") {
        return "---\nname: aws-iam\ndescription: Verified corrections for IAM behaviors agents get wrong.\n---\n\n# AWS IAM\n\nCheck the trust policy before the permissions policy.\n".to_string();
    }
    if path.ends_with(".json") {
        return "{\n  \"model\": \"opus\",\n  \"permissions\": { \"allow\": [\"Bash(bun test)\"] }\n}\n".to_string();
    }
    "# Rules for this project\n\nUse bun, not npm.\nRun `bun test` before you commit.\n".to_string()
}

fn sync_report(synced: bool) -> Value {
    let text = if synced {
        include_str!("agents_hub_fixture/sync-report-synced.json")
    } else {
        include_str!("agents_hub_fixture/sync-report.json")
    };
    serde_json::from_str(text).expect("the Agent Sync fixture report")
}

/// The fixture plan with the groups that have nothing to change the app's planner also reports
/// (`moveBackups`, `removeRedundantLinks`), which the sheet must leave out; `syncplanempty` has
/// no change in any group at all.
fn sync_plan(all_in_sync: bool) -> Value {
    let mut plan: Value = serde_json::from_str(include_str!("agents_hub_fixture/sync-plan.json"))
        .expect("the Agent Sync fixture plan");
    let groups = plan["groups"].as_array_mut().expect("plan groups");
    if all_in_sync {
        groups.clear();
    }
    for (kind, title) in [
        ("moveBackups", "Move backup folders out of skills folders"),
        (
            "removeRedundantLinks",
            "Remove links agents that read ~/.agents/skills do not need",
        ),
    ] {
        groups.insert(
            0,
            json!({
                "changeCount": 0,
                "enabledByDefault": true,
                "kind": kind,
                "ops": [],
                "title": title,
            }),
        );
    }
    plan
}

/// gxserver's answer to one of the Hub's calls, from the fixtures; `None` never answers.
fn rpc_answer(path: &str, params: &Value, state: &str) -> Option<Result<Value, String>> {
    let answer = match path {
        "/api/readAgentsHub" => match state {
            "loading" => return None,
            "error" => return Some(Err("gxserver isn't answering.".into())),
            _ => library(state),
        },
        "/api/readAgentsHubSkill" => {
            skill_detail(params["name"].as_str().unwrap_or_default(), state)
        }
        "/api/readAgentsHubFile" => {
            let path = params["path"].as_str().unwrap_or_default();
            if state == "builtinmissing" {
                return Some(Ok(
                    json!({ "path": path, "content": "", "revision": "", "exists": false }),
                ));
            }
            json!({ "path": path, "content": file_body(path), "revision": "r1", "exists": true })
        }
        "/api/saveAgentsHubFile" if state == "conflict" => json!({
            "conflict": true,
            "content": "# Rules for this project\n\nUse pnpm.\n",
            "revision": "r2",
        }),
        "/api/saveAgentsHubFile" => {
            eprintln!(
                "save {}: {} bytes",
                params["path"].as_str().unwrap_or_default(),
                params["content"].as_str().unwrap_or_default().len()
            );
            json!({ "saved": true, "revision": "r2" })
        }
        "/api/compareAgentsHubSkill" => json!({
            "shared": { "skillFile": "/home/me/.agents/skills/aws-iam/SKILL.md", "content": file_body("SKILL.md") },
            "own": { "skillFile": "/home/me/.claude/skills/aws-iam/SKILL.md", "content": "---\nname: aws-iam\ndescription: IAM help.\n---\n\n# AWS IAM (older copy)\n\nCheck the permissions policy first.\n" },
            "changedFiles": ["SKILL.md", "references/trust.md"],
        }),
        "/api/searchAgentsHubSkills" => json!({ "results": [
            { "id": "anthropics/skills/pdf", "name": "pdf", "skillId": "pdf", "source": "anthropics/skills", "installs": 48210 },
            { "id": "anthropics/skills/docx", "name": "docx", "skillId": "docx", "source": "anthropics/skills", "installs": 30987 },
            { "id": "someone/pdf-tools/pdf-forms", "name": "pdf-forms", "skillId": "pdf-forms", "source": "someone/pdf-tools", "installs": 1204 },
        ]}),
        "/api/previewAgentsHubSkill" => json!({
            "repository": "anthropics/skills",
            "skills": [{
                "folder": "skills/pdf",
                "name": "pdf",
                "description": "Read, fill and make PDF files.",
                "content": "---\nname: pdf\ndescription: Read, fill and make PDF files.\n---\n\n# PDF\n\nUse pypdf to read and fill forms.\n",
                "fileCount": 12,
            }],
        }),
        "/api/addAgentsHubSkill" => {
            json!({ "name": "pdf", "skillFile": "/home/me/.agents/skills/pdf/SKILL.md", "linked": [] })
        }
        other => {
            eprintln!("rpc {other} {params}");
            json!({ "ok": true, "notReached": [] })
        }
    };
    Some(Ok(answer))
}

/// Answers after the window exists, the way the app answers from its background executor.
fn later(cx: &mut App, answer: impl FnOnce(&mut App) + 'static) {
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(30))
            .await;
        cx.update(answer);
    })
    .detach();
}

fn deliver(
    slot: &Slot,
    cx: &mut App,
    update: impl FnOnce(
        &mut GpuiAgentsHubModalWindow,
        &mut gpui::Window,
        &mut gpui::Context<GpuiAgentsHubModalWindow>,
    ),
) {
    let target = slot.borrow().clone();
    let Some((window, view)) = target else {
        eprintln!("agents hub demo: no window yet");
        return;
    };
    if let Err(error) = window.update(cx, |_root, window, cx| {
        view.update(cx, |modal, cx| update(modal, window, cx));
    }) {
        eprintln!("agents hub demo: {error}");
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    gpui_component::Theme::change(
        if demo.palette.light {
            gpui_component::ThemeMode::Light
        } else {
            gpui_component::ThemeMode::Dark
        },
        None,
        cx,
    );
    let initial_tab = match state.as_str() {
        "hooks" => AgentsHubTab::Hooks,
        "settings" => AgentsHubTab::Configs,
        s if s.starts_with("sync") && !s.starts_with("syncagent:") => AgentsHubTab::Sync,
        _ => AgentsHubTab::Skills,
    };
    let slot: Slot = Rc::new(RefCell::new(None));
    let host_slot = slot.clone();
    let host_state = state.clone();
    let host: AgentsHubModalHost = Rc::new(move |command, cx: &mut App| {
        let slot = host_slot.clone();
        let state = host_state.clone();
        match command {
            AgentsHubModalCommand::Rpc {
                path,
                params,
                request_id,
                ..
            } => {
                let Some(answer) = rpc_answer(&path, &params, &state) else {
                    return;
                };
                later(cx, move |cx| {
                    deliver(&slot, cx, |modal, window, cx| {
                        modal.receive_rpc(&request_id, answer, window, cx)
                    });
                });
            }
            AgentsHubModalCommand::OpenPath { path } => eprintln!("open path {path}"),
            AgentsHubModalCommand::OpenInBuiltInEditor { file_path } => {
                eprintln!("open in built-in editor {file_path}");
                cx.quit();
            }
            AgentsHubModalCommand::ReadOtherComputer { .. } => {}
            AgentsHubModalCommand::NewChat { draft, .. } => eprintln!("new chat: {draft}"),
            AgentsHubModalCommand::OpenConnectors => eprintln!("open Settings › Connectors"),
            AgentsHubModalCommand::Toast { tone, title, body } => {
                eprintln!("toast {tone}: {title} · {body}")
            }
            AgentsHubModalCommand::Copied => eprintln!("copied (copy sound)"),
            AgentsHubModalCommand::SetWordWrap { wrap } => eprintln!("word wrap {wrap}"),
            AgentsHubModalCommand::RequestSyncReport => {
                if state == "syncloading" {
                    return;
                }
                let report = if state == "syncerror" {
                    SyncReport::from_json(json!({
                        "errorMessage": "HOME is not set.",
                        "type": "agentSyncReport",
                    }))
                } else {
                    SyncReport::from_json(sync_report(state == "syncsynced"))
                };
                later(cx, move |cx| {
                    if let Some(report) = report {
                        deliver(&slot, cx, |modal, _window, cx| {
                            modal.receive_sync_report(report, cx)
                        });
                    }
                });
            }
            AgentsHubModalCommand::RequestSyncPlan { scope, .. } => {
                let mut plan = sync_plan(state == "syncplanempty");
                plan["scope"] = json!(scope);
                let plan = SyncPlan::from_json(plan);
                later(cx, move |cx| {
                    if let Some(plan) = plan {
                        deliver(&slot, cx, |modal, _window, cx| {
                            modal.receive_sync_plan(plan, cx)
                        });
                    }
                });
            }
            AgentsHubModalCommand::ApplySyncPlan { scope, groups, .. } => {
                eprintln!("apply {scope}: {groups:?}");
                let result = SyncApplyResult::from_json(apply_result(&scope));
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    cx.update(|cx| {
                        if let Some(result) = result {
                            deliver(&slot, cx, |modal, _window, cx| {
                                modal.receive_sync_apply_result(result, cx)
                            });
                        }
                    });
                })
                .detach();
            }
            AgentsHubModalCommand::Close => {
                eprintln!("close");
                cx.quit();
            }
        }
    });
    let config = AgentsHubModalConfig {
        palette: demo.palette,
        initial_tab,
        // `skill:<name>` opens the Hub on that skill, as the Session details panel's skill rows do.
        initial_skill: state.strip_prefix("skill:").map(str::to_string),
        initial_skill_path: None,
        // `syncagent:<id>` opens Sharing between agents on that agent's card, as Settings >
        // Agents' Skills button does.
        initial_agent: state.strip_prefix("syncagent:").map(str::to_string),
        word_wrap: state == "wrap",
        embedded: false,
        backdrop: None,
    };
    let (window, view) = super::open_large_modal_window(
        AGENTS_HUB_MODAL_WIDTH,
        AGENTS_HUB_MODAL_HEIGHT,
        move |window, cx| cx.new(|cx| GpuiAgentsHubModalWindow::new(config, host, window, cx)),
        cx,
    );
    *slot.borrow_mut() = Some((window, view));
    let preview_slot = slot.clone();
    cx.spawn(async move |cx| {
        // Let the library and the report land before the preview state is set.
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        cx.update(|cx| apply_preview_state(&preview_slot, &state, cx));
    })
    .detach();
}

fn apply_result(scope: &str) -> Value {
    json!({
        "done": [
            { "path": "~/.kiro/skills/faster-chrome-devtools-skill", "verb": "unlink" },
            { "path": "~/.claude/skills/ghostex-cli", "target": "../../.agents/skills/ghostex-cli", "verb": "link" },
        ],
        "enabledGroups": ["removeDangling", "perSkillLinks"],
        "failed": [
            {
                "error": "Permission denied (os error 13)",
                "op": { "path": "~/.config/opencode/skills/test", "verb": "unlink" },
            }
        ],
        "generatedAt": "2026-09-16T12:00:00.000Z",
        "plan": sync_plan(false),
        "scope": scope,
        "skippedKeeps": 3,
        "type": "agentSyncApplyResult",
    })
}

/// Presses `keys` in the Hub window, the way a user would.
fn press(slot: &Slot, keys: &str, cx: &mut App) {
    let target = slot.borrow().clone();
    let Some((window, _view)) = target else {
        return;
    };
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let keys = keys.replace("primary", primary);
    // Through the untyped handle: the typed one leases `Root`, which the dispatched event
    // re-enters while it re-renders the window.
    let any_window: gpui::AnyWindowHandle = window.into();
    let _ = any_window.update(cx, |_root, window, cx| {
        if let Ok(keystroke) = gpui::Keystroke::parse_with_os(&keys, cx.platform_info().os) {
            window.dispatch_keystroke(keystroke, cx);
        }
    });
}

/// The project's AGENTS.md, as Home's Instructions row opens it.
fn agents_md() -> HubView {
    HubView::File(HubFileTarget {
        path: "/home/me/dev/my-app/AGENTS.md".into(),
        title: "AGENTS.md".into(),
        subtitle: "my-app · project folder".into(),
        readers: vec!["claude".into(), "codex".into(), "pi".into()],
        instructions: true,
        ..HubFileTarget::default()
    })
}

fn apply_preview_state(slot: &Slot, state: &str, cx: &mut App) {
    let state_name = state.to_string();
    let state = state.to_string();
    let key = match state.as_str() {
        "keysave" => Some("primary-s"),
        "keyescape" => Some("escape"),
        "keyclose" | "builtinback" => Some("escape"),
        _ => None,
    };
    deliver(slot, cx, move |modal, window, cx| match state.as_str() {
        "search" => modal.preview_search("aws", window, cx),
        "allskills" => modal.all_skills_open = true,
        "skill" | "varies" | "compare" | "remove" | "keyescape" => {
            modal.open_view(HubView::Skill("aws-iam".into()), window, cx);
            match state.as_str() {
                "compare" => modal.open_compare("aws-iam".into(), "claude".into(), cx),
                "remove" => modal.dialog = Some(HubDialog::Remove("aws-iam".into())),
                _ => {}
            }
        }
        "file" | "wrap" | "conflict" | "dirty" | "unsaved" | "keysave" => {
            modal.open_view(agents_md(), window, cx)
        }
        "folders" => modal.open_view(HubView::Folders, window, cx),
        "builtin" => modal.open_view(HubView::BuiltIn("codex".into()), window, cx),
        "builtinskill" | "builtinmissing" | "builtinback" => {
            modal.open_view(HubView::BuiltIn("codex".into()), window, cx);
            let skill = modal.library.as_ref().and_then(|library| {
                library.built_in_at("/home/me/.codex/skills/.system/imagegen/SKILL.md")
            });
            if let Some(skill) = skill {
                modal.open_view(HubView::BuiltInSkill(skill), window, cx);
            }
        }
        "commands" => modal.open_view(HubView::Commands, window, cx),
        "fixclaude" => {
            if let Some(problem) = modal
                .library
                .as_ref()
                .and_then(|library| library.attention.first().cloned())
            {
                modal.run_problem_action(problem, cx);
            }
        }
        "add" | "addlink" | "addwrite" | "addreview" => {
            modal.open_add(window, cx);
            match state.as_str() {
                "add" => modal.preview_add_search("pdf", window, cx),
                "addlink" => modal.set_add_step(AddStep::Link, window, cx),
                "addwrite" => modal.set_add_step(AddStep::Write, window, cx),
                _ => modal.preview_result("anthropics/skills/pdf".into(), cx),
            }
        }
        "syncdetail" => modal.preview_select_sync_agent("kiro-cli", cx),
        "syncnotinstalled" => modal.preview_select_sync_agent("goose", cx),
        "syncfix" => modal.preview_open_fix("danglingLinks", cx),
        "syncplan" | "syncplanempty" => modal.open_sync_plan("all".to_string(), None, cx),
        "syncresult" => {
            modal.open_sync_plan("all".to_string(), None, cx);
            modal.apply_sync_plan(cx);
        }
        "syncprofiles" => modal.preview_sync_filter_all_with_profiles("claude-code", cx),
        _ => {}
    });
    let slot = slot.clone();
    let state = state_name;
    // The file and the skill's page arrive first; then the edit, and then the key.
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        cx.update(|cx| {
            deliver(&slot, cx, |modal, window, cx| match state.as_str() {
                "dirty" | "unsaved" | "keysave" | "conflict" => {
                    modal.preview_type_in_editor("Run `bun run lint` too.\n", window, cx);
                    match state.as_str() {
                        "unsaved" => modal.go_back(window, cx),
                        "conflict" => modal.save_file(window, cx),
                        _ => {}
                    }
                }
                _ => {}
            });
        });
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        if let Some(key) = key {
            cx.update(|cx| press(&slot, key, cx));
        }
    })
    .detach();
}
