//! The one-click fixes behind Needs attention and Instructions' Create: add `@AGENTS.md` to a
//! project's CLAUDE.md, take away broken skill links, keep a problem dismissed, and set up Rules
//! for every project through Agent Sync's own steps.

use std::fs;

use ghostex_agent_sync::{PlanGroupKind, PlanOptions, PointerPolicy};
use serde_json::{json, Map, Value};

use super::attention::{broken_skill_links, claude_import_problem_id, dismiss};
use super::read::project_param;
use crate::domain::DomainStateError;
use crate::paths::GxserverPaths;

fn failed(message: impl Into<String>) -> DomainStateError {
    DomainStateError::bad_request(message.into())
}

/// `/api/fixAgentsHubProblem {action, projectPath?, id?}`.
pub(crate) fn fix_agents_hub_problem(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    match params.get("action").and_then(Value::as_str).unwrap_or("") {
        "addClaudeImport" => {
            let project = project_param(params)?.ok_or_else(|| failed("Pick a project first."))?;
            let claude_md = project.join("CLAUDE.md");
            let text = fs::read_to_string(&claude_md)
                .map_err(|error| failed(format!("Couldn't open CLAUDE.md: {error}")))?;
            if !super::instructions::claude_imports_agents_md(&claude_md) {
                fs::write(&claude_md, format!("@AGENTS.md\n\n{text}"))
                    .map_err(|error| failed(format!("Couldn't save CLAUDE.md: {error}")))?;
            }
            Ok(json!({ "ok": true }))
        }
        "keepSeparate" => {
            let project = project_param(params)?.ok_or_else(|| failed("Pick a project first."))?;
            dismiss(paths, &claude_import_problem_id(&project)).map_err(failed)?;
            Ok(json!({ "ok": true }))
        }
        "hideRulesFileCut" => {
            let project = project_param(params)?.ok_or_else(|| failed("Pick a project first."))?;
            dismiss(paths, &super::rules_file_cut::hidden_id(&project)).map_err(failed)?;
            Ok(json!({ "ok": true }))
        }
        "fixBrokenLinks" => {
            // Twice: a link into a removed broken `~/.agents/skills` link only dangles afterwards.
            let mut removed = 0;
            for _ in 0..2 {
                let report = ghostex_agent_sync::scan(&paths.home_dir);
                for link in broken_skill_links(&report, &paths.home_dir) {
                    if ghostex_agent_sync::fsx::is_dangling_link(&link)
                        && ghostex_agent_sync::fsx::remove_link(&link).is_ok()
                    {
                        removed += 1;
                    }
                }
            }
            Ok(json!({ "ok": true, "removed": removed }))
        }
        "createEveryProjectRules" => create_every_project_rules(paths),
        _ => Err(failed("Ghostex doesn't know that fix.")),
    }
}

/// Starts `~/.agents/main.md` from the fullest instructions file an agent already has (or a short
/// template when none has one), then points every agent's own instruction file at it, backing up
/// what was there (Agent Sync's 2B rule).
fn create_every_project_rules(paths: &GxserverPaths) -> Result<Value, DomainStateError> {
    let home = &paths.home_dir;
    let main = super::instructions::main_md_path(home);
    let empty = |main: &std::path::Path| {
        fs::read_to_string(main)
            .unwrap_or_default()
            .trim()
            .is_empty()
    };
    if empty(&main) {
        if let Some(parent) = main.parent() {
            fs::create_dir_all(parent).map_err(|error| failed(error.to_string()))?;
        }
        if !main.is_file() {
            // Empty counts as missing for the seed step.
            fs::write(&main, "")
                .map_err(|error| failed(format!("Couldn't make main.md: {error}")))?;
        }
        let seed = PlanOptions {
            seed_main_from: Some("richest".into()),
            ..PlanOptions::default()
        };
        // Nothing to seed from is fine: the template below covers it.
        let _ = ghostex_agent_sync::apply(home, &seed, &[PlanGroupKind::SeedMainMd]);
        if empty(&main) {
            fs::write(
                &main,
                "# Rules for every project\n\nWrite the rules every agent should follow in every project.\n",
            )
            .map_err(|error| failed(format!("Couldn't make main.md: {error}")))?;
        }
    }
    let pointers = PlanOptions {
        pointer_policy: PointerPolicy::Replace,
        ..PlanOptions::default()
    };
    let result = ghostex_agent_sync::apply(home, &pointers, &[PlanGroupKind::PointerFiles]);
    Ok(json!({
        "ok": result.failed.is_empty(),
        "path": main.to_string_lossy(),
        "failed": result.failed.iter().map(|failure| failure.error.clone()).collect::<Vec<_>>(),
    }))
}
