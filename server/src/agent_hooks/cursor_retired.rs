//! Takes Ghostex's own hooks and status line out of Cursor's config once no Cursor CLI session
//! runs here, now that Cursor CLI is no longer offered (agents/retired.rs).
//!
//! CDXC:AgentHooks 2026-12-03 DECISION:
//! The user, on the Cursor CLI page (Q5986): "Remove Ghostex's own hooks and status line from
//! ~/.cursor", leaving the person's own Cursor settings alone. Open Cursor sessions keep running
//! until they are closed (Q5982), and their status comes from those hooks, so the removal waits
//! until none runs: every upkeep pass checks, and the first pass with no Cursor session does it
//! (later passes find nothing). Only Ghostex's hook commands come out of `hooks.json` and only its
//! `statusLine` out of `cli-config.json` (the user's own command it wrapped comes back), through
//! the same removal Uninstall all runs; a portable copy never touches another Ghostex's hooks.

use std::sync::atomic::{AtomicBool, Ordering};

use super::config::{HookDefinition, HookPaths};
use super::cursor_statusline::remove_cursor_statusline;
use super::foreign_owner::hooks_belong_to_another_ghostex;
use super::install::{inspect_agent_hook_installation, uninstall_agent_hook_entries};
use super::probing::push_unique_path;
use super::resolution::provider_hook_paths;
use crate::agents::retired::CURSOR_AGENT_ID;
use crate::server::AppState;

/// Cleanup only, including upgrades that skipped the deprecation release.
pub(super) const CURSOR_HOOK: HookDefinition = HookDefinition {
    agent_id: CURSOR_AGENT_ID,
    cli_command: "cursor-agent",
};

/// Set once a pass found nothing of Ghostex's left in Cursor's config: later passes skip the
/// sessions read.
static DONE: AtomicBool = AtomicBool::new(false);

/// Whether a Cursor CLI session is running here.
fn cursor_session_running(state: &AppState) -> Option<bool> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
    let facts = repository.list_session_agent_facts().ok()?;
    Some(facts.iter().any(|facts| {
        facts.agent_id.as_deref() == Some(CURSOR_AGENT_ID) && facts.lifecycle_state == "running"
    }))
}

/// One pass: removes Ghostex's Cursor hooks and status line when no Cursor session runs. Returns
/// the config files it changed.
pub(crate) fn remove_when_no_cursor_session(state: &AppState) -> Vec<String> {
    if DONE.load(Ordering::Relaxed) || cursor_session_running(state) != Some(false) {
        return Vec::new();
    }
    let hook_paths = HookPaths::from_paths(&state.paths);
    let definition = &CURSOR_HOOK;
    let provider_paths = provider_hook_paths(CURSOR_AGENT_ID, &hook_paths);
    if hooks_belong_to_another_ghostex(definition, &provider_paths) {
        DONE.store(true, Ordering::Relaxed);
        return Vec::new();
    }
    let mut changed = Vec::new();
    let mut failed = false;
    if inspect_agent_hook_installation(definition, &hook_paths, &provider_paths)
        .ghostex_hook_present
    {
        match uninstall_agent_hook_entries(definition, &hook_paths) {
            Ok(removed) => {
                for path in removed {
                    push_unique_path(&mut changed, path);
                }
            }
            Err(_) => failed = true,
        }
    }
    for hooks_path in &provider_paths {
        match remove_cursor_statusline(hooks_path) {
            Ok(Some(path)) => push_unique_path(&mut changed, super::probing::path_string(&path)),
            Ok(None) => {}
            Err(_) => failed = true,
        }
    }
    // A file that could not be edited is tried again on the next pass.
    if !failed {
        DONE.store(true, Ordering::Relaxed);
    }
    changed
}
