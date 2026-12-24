//! Two-Mode Coordinator Customization (`Ghostex Coordinator` vs `Custom Coordinator`),
//! global (`All projects`) + per-project (worktree-inheriting) overrides, opt-in features,
//! guards & limits, and optional markdown file sync.
//!
//! CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1111):
//! User, after rejecting single-project and inline-textarea proposals on GitHub #1534:
//! "please give this request to Coordinators V2 Architecture Prototype so he can figure out best
//! way to change coordinator instructions and do custom coordinator in a new modal in settings."
//! On "Customize Coordinators: new Settings modal" (Q1108-Q1111) they picked:
//! - Q1108 `two-mode-modal`: dedicated Settings modal with Scope picker (`All projects (default)`
//!   or any project) and a 2-way Mode switch (`Ghostex Coordinator` vs `Custom Coordinator`).
//!   `Ghostex Coordinator` edits shipped sections, extra rules, worker rules, and guards while
//!   untouched sections keep receiving v2 updates; `Custom Coordinator` replaces shipped rules
//!   with the user's own coordinator + worker prompts and opt-in Ghostex features.
//! - Q1109 `inline-plus-files`: edit directly inside the modal with optional `"Edit as files"`
//!   sync to `~/.config/ghostex/coordinator/` (global) or `<project>/.ghostex/coordinator/`
//!   (per-project), live-reloading edits made in external editors.
//! - Q1110 `minimal-opt-in`: when Custom Coordinator mode is active, turns off Ghostex's
//!   opinionated reply-length Stop guard, drift reminders, and built-in subagent lock by default
//!   while keeping opt-in switches for Work items, Inbox & Live pages, and Auto-heal; wire and
//!   protocol framing (`<ghostex-system>`, `<ghostex-page-answers>`, sender headers, 11.2.1+
//!   phone safety) always stay protected.
//! - Q1111 `consolidate-into-modal`: replace the split Playbook sheets and buried Power User
//!   Flags > Checks per project with one `"Customize coordinator"` row in Settings > Coordinators
//!   while keeping existing RPC fields and `coordinatorChecksByProject` backwards-compatible for
//!   older phones (11.2.1+) and CLI callers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::Utc;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::playbook::{PlaybooksSnapshot, COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS};
use super::records::{now_iso, sql_error};
use super::role::coordinator_playbook;
use crate::domain::{DomainRepository, DomainStateError};
use crate::paths::GxserverPaths;

/// SQLite `metadata` key holding two-mode customization across all projects and per project.
const CUSTOMIZATION_METADATA_KEY: &str = "coordinatorCustomization";

/// Friendly starter prompt offered in Custom Coordinator mode ("Minimal starter").
pub const MINIMAL_CUSTOM_COORDINATOR_STARTER: &str = "# Custom Coordinator\n\n\
You coordinate work for this project. Answer short questions directly, start worker threads (`ghostex coordinator start-thread`) for larger coding or research tasks, and keep replies concise and direct.";

/// Friendly starter worker prompt offered in Custom Coordinator mode.
pub const MINIMAL_CUSTOM_WORKER_STARTER: &str = "Finish the assigned task cleanly, verify your changes, and return a concise summary of what changed, what you checked, and any caveats.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CoordinatorMode {
    Ghostex,
    Custom,
}

impl CoordinatorMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ghostex => "ghostex",
            Self::Custom => "custom",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ghostex" | "default" | "shipped" => Some(Self::Ghostex),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScopeGuards {
    pub reply_length_check: Option<bool>,
    pub reply_max_lines: Option<usize>,
    pub reply_max_chars: Option<usize>,
    pub reminders: Option<bool>,
    pub block_subagents: Option<bool>,
}

impl ScopeGuards {
    pub fn is_empty(&self) -> bool {
        self.reply_length_check.is_none()
            && self.reply_max_lines.is_none()
            && self.reply_max_chars.is_none()
            && self.reminders.is_none()
            && self.block_subagents.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScopeFeatures {
    pub work_items: Option<bool>,
    pub inbox_and_pages: Option<bool>,
    pub auto_heal: Option<bool>,
    /// Experimental: start a fresh backend conversation with a compact handover packet when a
    /// Coordinator v2 hits its compaction threshold instead of running `/compact` in place.
    /// Defaults to `false` (Q1117).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fresh_chat_rollover: Option<bool>,
}

impl ScopeFeatures {
    pub fn is_empty(&self) -> bool {
        self.work_items.is_none()
            && self.inbox_and_pages.is_none()
            && self.auto_heal.is_none()
            && self.fresh_chat_rollover.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScopeCustomization {
    pub mode: Option<CoordinatorMode>,
    pub custom_coordinator_prompt: Option<String>,
    pub worker_rules: Option<String>,
    pub extra_rules: Option<String>,
    pub guards: ScopeGuards,
    pub features: ScopeFeatures,
    pub file_sync_enabled: bool,
    pub updated_at: String,
    pub files_synced_at_ms: i64,
}

impl ScopeCustomization {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none()
            && self
                .custom_coordinator_prompt
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self
                .worker_rules
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self
                .extra_rules
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            && self.guards.is_empty()
            && self.features.is_empty()
            && !self.file_sync_enabled
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomizationStore {
    pub all_projects: ScopeCustomization,
    pub projects: BTreeMap<String, ScopeCustomization>,
}

impl CustomizationStore {
    pub fn read(db: &Connection) -> Result<Self, DomainStateError> {
        let raw = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [CUSTOMIZATION_METADATA_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(sql_error)?;
        let Some(raw) = raw else {
            return Ok(Self::default());
        };
        Ok(serde_json::from_str::<Self>(&raw).unwrap_or_default())
    }

    pub fn write(&self, db: &Connection) -> Result<(), DomainStateError> {
        let serialized = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string());
        db.execute(
            r#"
            INSERT INTO metadata (key, value, updatedAt)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
            "#,
            rusqlite::params![CUSTOMIZATION_METADATA_KEY, serialized, now_iso()],
        )
        .map_err(sql_error)?;
        Ok(())
    }
}

/// Fully resolved customization in effect for one scope (`All projects` or a specific project).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCustomization {
    pub mode: CoordinatorMode,
    pub inherits_mode: bool,
    pub custom_coordinator_prompt: String,
    pub worker_rules: String,
    pub extra_rules: String,
    pub reply_length_check: bool,
    pub reply_max_lines: Option<usize>,
    pub reply_max_chars: Option<usize>,
    pub reminders: bool,
    pub block_subagents: bool,
    pub work_items: bool,
    pub inbox_and_pages: bool,
    pub auto_heal: bool,
    pub fresh_chat_rollover: bool,
    pub has_explicit_reply_length: bool,
    pub has_explicit_reminders: bool,
    pub has_explicit_block_subagents: bool,
}

impl Default for ResolvedCustomization {
    fn default() -> Self {
        Self {
            mode: CoordinatorMode::Ghostex,
            inherits_mode: false,
            custom_coordinator_prompt: String::new(),
            worker_rules: String::new(),
            extra_rules: String::new(),
            reply_length_check: true,
            reply_max_lines: None,
            reply_max_chars: None,
            reminders: true,
            block_subagents: true,
            work_items: true,
            inbox_and_pages: true,
            auto_heal: true,
            fresh_chat_rollover: false,
            has_explicit_reply_length: false,
            has_explicit_reminders: false,
            has_explicit_block_subagents: false,
        }
    }
}

/// Resolves the owner checkout project id & folder path (worktrees inherit their parent checkout).
fn owner_project(
    repository: &DomainRepository<'_>,
    project_id: Option<&str>,
) -> Option<(String, String, Option<PathBuf>)> {
    let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
    let project = repository.get_project(pid).ok().flatten()?;
    let parent_id = project
        .pointer("/worktree/parentProjectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let owner = parent_id
        .and_then(|parent| repository.get_project(parent).ok().flatten())
        .unwrap_or(project);
    let id = owner.get("projectId")?.as_str()?.trim().to_string();
    let name = owner
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let path = owner
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    Some((id, name, path))
}

/// Folder holding editable prompt files for a scope:
/// - `All projects`: `<config_dir>/coordinator/` (e.g. `~/.config/ghostex/coordinator/`)
/// - Specific project: `<projectPath>/.ghostex/coordinator/`
pub fn scope_files_dir(paths: &GxserverPaths, project_path: Option<&Path>) -> PathBuf {
    match project_path {
        Some(path) => path.join(".ghostex").join("coordinator"),
        None => paths.app_config_dir.join("coordinator"),
    }
}

fn file_mtime_ms(path: &Path) -> Option<i64> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let dur = modified.duration_since(UNIX_EPOCH).ok()?;
    Some(dur.as_millis() as i64)
}

fn read_trimmed_file(path: &Path) -> Option<(String, i64)> {
    let mtime = file_mtime_ms(path)?;
    let content = std::fs::read_to_string(path).ok()?;
    Some((content.trim().to_string(), mtime))
}

/// Pulls newer edits from `<files_dir>/{coordinator,worker,extra}.md` into `scope` when those
/// files exist on disk with a modification time newer than `scope.files_synced_at_ms`.
fn overlay_disk_files(scope: &mut ScopeCustomization, dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let mut changed = false;
    let mut newest = scope.files_synced_at_ms;
    for (file, slot) in [
        ("coordinator.md", "coordinator"),
        ("worker.md", "worker"),
        ("extra.md", "extra"),
    ] {
        let p = dir.join(file);
        let Some((text, mtime)) = read_trimmed_file(&p) else {
            continue;
        };
        if mtime <= scope.files_synced_at_ms {
            continue;
        }
        newest = newest.max(mtime);
        let next = (!text.is_empty()).then_some(text);
        match slot {
            "coordinator" => {
                if scope.custom_coordinator_prompt != next {
                    scope.custom_coordinator_prompt = next;
                    changed = true;
                }
            }
            "worker" => {
                if scope.worker_rules != next {
                    scope.worker_rules = next;
                    changed = true;
                }
            }
            "extra" => {
                if scope.extra_rules != next {
                    scope.extra_rules = next;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if changed {
        scope.files_synced_at_ms = newest;
        scope.updated_at = now_iso();
    }
    changed
}

/// Resolves the effective customization for `project_id` (`None` = `All projects`).
pub fn resolve_customization(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
) -> ResolvedCustomization {
    let saved = CustomizationStore::read(db);
    // After a failed read the store below is empty; writing it would erase every project's.
    let may_write = saved.is_ok();
    let mut store = saved.unwrap_or_default();
    let owner = owner_project(repository, project_id);

    // Live-reload any newer edits saved via "Edit as files".
    if !cfg!(test) {
        let mut dirty = false;
        let global_dir = scope_files_dir(paths, None);
        if store.all_projects.file_sync_enabled || global_dir.is_dir() {
            if overlay_disk_files(&mut store.all_projects, &global_dir) {
                dirty = true;
            }
        }
        if let Some((ref oid, _, Some(ref ppath))) = owner {
            let proj_dir = scope_files_dir(paths, Some(ppath));
            if store.projects.get(oid).is_some_and(|s| s.file_sync_enabled) || proj_dir.is_dir() {
                let entry = store.projects.entry(oid.clone()).or_default();
                if overlay_disk_files(entry, &proj_dir) {
                    dirty = true;
                }
            }
        }
        if dirty && may_write {
            let _ = store.write(db);
        }
    }

    let global = &store.all_projects;
    let project = owner
        .as_ref()
        .and_then(|(oid, _, _)| store.projects.get(oid));

    let global_mode = global.mode.unwrap_or(CoordinatorMode::Ghostex);
    let (mode, inherits_mode) = match project.and_then(|p| p.mode) {
        Some(m) => (m, false),
        None => (global_mode, project_id.is_some()),
    };

    let custom_coordinator_prompt = project
        .and_then(|p| p.custom_coordinator_prompt.as_deref())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            global
                .custom_coordinator_prompt
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_default()
        .trim()
        .to_string();

    let worker_rules = project
        .and_then(|p| p.worker_rules.as_deref())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            global
                .worker_rules
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_default()
        .trim()
        .to_string();

    let extra_rules = project
        .and_then(|p| p.extra_rules.as_deref())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            global
                .extra_rules
                .as_deref()
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_default()
        .trim()
        .to_string();

    // Mode-aware defaults (`Q1110 minimal-opt-in`):
    // Ghostex mode defaults guards ON; Custom mode defaults opinionated guards OFF.
    // A project that switches away from global_mode starts from its own mode's guard defaults
    // instead of inheriting the other mode's explicit guard booleans.
    let mode_guard_default = mode == CoordinatorMode::Ghostex;
    let same_mode_as_global = project
        .and_then(|p| p.mode)
        .is_none_or(|m| m == global_mode);
    let inherit_guard = |proj_val: Option<bool>, glob_val: Option<bool>| {
        if same_mode_as_global {
            proj_val.or(glob_val)
        } else {
            proj_val
        }
    };
    let explicit_reply = inherit_guard(
        project.and_then(|p| p.guards.reply_length_check),
        global.guards.reply_length_check,
    );
    let explicit_reminders = inherit_guard(
        project.and_then(|p| p.guards.reminders),
        global.guards.reminders,
    );
    let explicit_subagents = inherit_guard(
        project.and_then(|p| p.guards.block_subagents),
        global.guards.block_subagents,
    );

    ResolvedCustomization {
        mode,
        inherits_mode,
        custom_coordinator_prompt,
        worker_rules,
        extra_rules,
        reply_length_check: explicit_reply.unwrap_or(mode_guard_default),
        reply_max_lines: project
            .and_then(|p| p.guards.reply_max_lines)
            .or(global.guards.reply_max_lines),
        reply_max_chars: project
            .and_then(|p| p.guards.reply_max_chars)
            .or(global.guards.reply_max_chars),
        reminders: explicit_reminders.unwrap_or(mode_guard_default),
        block_subagents: explicit_subagents.unwrap_or(mode_guard_default),
        work_items: project
            .and_then(|p| p.features.work_items)
            .or(global.features.work_items)
            .unwrap_or(true),
        inbox_and_pages: project
            .and_then(|p| p.features.inbox_and_pages)
            .or(global.features.inbox_and_pages)
            .unwrap_or(true),
        auto_heal: project
            .and_then(|p| p.features.auto_heal)
            .or(global.features.auto_heal)
            .unwrap_or(true),
        fresh_chat_rollover: project
            .and_then(|p| p.features.fresh_chat_rollover)
            .or(global.features.fresh_chat_rollover)
            .unwrap_or(false),
        has_explicit_reply_length: explicit_reply.is_some(),
        has_explicit_reminders: explicit_reminders.is_some(),
        has_explicit_block_subagents: explicit_subagents.is_some(),
    }
}

/// Composes the effective coordinator guide text when `resolved.mode == CoordinatorMode::Custom`.
/// Wire/protocol safety stays Ghostex-owned; optional workflow hints appear only when opted in.
pub fn compose_custom_coordinator_guide(resolved: &ResolvedCustomization) -> String {
    let base = if resolved.custom_coordinator_prompt.trim().is_empty() {
        MINIMAL_CUSTOM_COORDINATOR_STARTER
    } else {
        resolved.custom_coordinator_prompt.trim()
    };
    let mut out = base.to_string();
    let mut extras = Vec::new();
    extras.push(
        "- Keep follow-ups (including implementation) with their original designer. Before each new thread run `ghostex coordinator panel show`, choose the first matching case and pass `--revision <revision> --rule <number|default>`. Turn your own simple switches on or off with `ghostex coordinator panel set <switch> <on|off>`; propose other panel edits with `ghostex coordinator panel propose --revision <revision> --body-file -` and wait for user review. Start worker threads with `ghostex coordinator start-thread --title \"<3 to 6 words>\" --task \"<brief>\"` and message running threads with `ghostex agents send <ref> \"<message>\"`."
            .to_string(),
    );
    if resolved.work_items {
        extras.push(
            "- Work items enabled: track work with `ghostex coordinator item now|step|wait|done|list` (`ghostex coordinator status`)."
                .to_string(),
        );
    }
    if resolved.inbox_and_pages {
        extras.push(
            "- Inbox & Live pages enabled: ask decisions with `ghostex needs-you add` or `ghostex visual build` + `ghostex show <file.html>`."
                .to_string(),
        );
    }
    out.push_str("\n\n## Ghostex tools\n");
    out.push_str(&extras.join("\n"));
    out
}

/// Exports the active scope's editable prompt files to disk and returns the folder path + file
/// list so the desktop can open it in the user's editor / file manager (`Q1109 inline-plus-files`).
pub fn export_scope_files(
    paths: &GxserverPaths,
    project_path: Option<&Path>,
    scope: &mut ScopeCustomization,
    global_extra_fallback: &str,
) -> Result<(PathBuf, Vec<String>), DomainStateError> {
    let dir = scope_files_dir(paths, project_path);
    std::fs::create_dir_all(&dir).map_err(|err| {
        DomainStateError::bad_request(format!(
            "Could not create coordinator files folder {}: {err}",
            dir.display()
        ))
    })?;
    let mut written = Vec::new();
    let coord_text = scope
        .custom_coordinator_prompt
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(MINIMAL_CUSTOM_COORDINATOR_STARTER);
    let worker_text = scope.worker_rules.as_deref().unwrap_or_default();
    let extra_text = scope
        .extra_rules
        .as_deref()
        .unwrap_or(global_extra_fallback);
    let readme = "# Ghostex Coordinator Files\n\n\
Edit these markdown files in any editor; Ghostex reloads saved changes automatically.\n\
- `coordinator.md`: your Custom Coordinator prompt (active when mode is Custom Coordinator).\n\
- `worker.md`: rules appended to worker threads (or full worker rules in Custom mode).\n\
- `extra.md`: extra rules appended after Ghostex Coordinator's shipped playbook.\n";

    let files = [
        ("coordinator.md", format!("{}\n", coord_text.trim())),
        (
            "worker.md",
            if worker_text.trim().is_empty() {
                String::new()
            } else {
                format!("{}\n", worker_text.trim())
            },
        ),
        (
            "extra.md",
            if extra_text.trim().is_empty() {
                String::new()
            } else {
                format!("{}\n", extra_text.trim())
            },
        ),
        ("README.md", readme.to_string()),
    ];
    let mut newest_ms = Utc::now().timestamp_millis();
    for (name, content) in files {
        let p = dir.join(name);
        std::fs::write(&p, content).map_err(|err| {
            DomainStateError::bad_request(format!("Could not write {}: {err}", p.display()))
        })?;
        if let Some(m) = file_mtime_ms(&p) {
            newest_ms = newest_ms.max(m);
        }
        written.push(name.to_string());
    }
    scope.file_sync_enabled = true;
    scope.files_synced_at_ms = newest_ms;
    Ok((dir, written))
}

/// Concise status summary shown on the consolidated Settings > Coordinators row (`Q1111`).
pub fn summary_badge(store: &CustomizationStore, playbooks: &PlaybooksSnapshot) -> String {
    let global_mode = store.all_projects.mode.unwrap_or(CoordinatorMode::Ghostex);
    let custom_proj_count = store
        .projects
        .values()
        .filter(|p| p.mode == Some(CoordinatorMode::Custom))
        .count();
    let edited_proj_count = store
        .projects
        .values()
        .filter(|p| !p.is_empty())
        .count()
        .max(playbooks.project_section_override_projects);

    if global_mode == CoordinatorMode::Custom {
        if edited_proj_count > 0 {
            return format!(
                "Custom Coordinator · All projects (+{edited_proj_count} project override{})",
                if edited_proj_count == 1 { "" } else { "s" }
            );
        }
        return "Custom Coordinator · All projects".to_string();
    }

    let mut parts: Vec<String> = Vec::new();
    if playbooks.global_section_overrides > 0 {
        parts.push(format!(
            "{} section{} edited",
            playbooks.global_section_overrides,
            if playbooks.global_section_overrides == 1 {
                ""
            } else {
                "s"
            }
        ));
    }
    if store
        .all_projects
        .extra_rules
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        parts.push("extra rules".to_string());
    }
    if store
        .all_projects
        .worker_rules
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        parts.push("worker rules".to_string());
    }
    let guards = &store.all_projects.guards;
    let global_guards_custom = guards.reply_length_check == Some(false)
        || guards.reminders == Some(false)
        || guards.block_subagents == Some(false)
        || guards.reply_max_lines.is_some()
        || guards.reply_max_chars.is_some();
    if global_guards_custom {
        parts.push("custom guards".to_string());
    }
    if custom_proj_count > 0 {
        parts.push(format!(
            "{custom_proj_count} custom project{}",
            if custom_proj_count == 1 { "" } else { "s" }
        ));
    } else if edited_proj_count > 0 {
        parts.push(format!(
            "{edited_proj_count} project override{}",
            if edited_proj_count == 1 { "" } else { "s" }
        ));
    }

    if parts.is_empty() {
        "Ghostex Coordinator v2 · Default".to_string()
    } else {
        format!("Ghostex Coordinator v2 · {}", parts.join(" · "))
    }
}

/// Builds the additive `customize` JSON object returned by `/api/readCoordinatorPlaybook` and
/// `/api/setCoordinatorPlaybook`.
pub fn customize_view(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
    effective_ghostex_guide: &str,
    playbooks: &PlaybooksSnapshot,
) -> Value {
    let store = CustomizationStore::read(db).unwrap_or_default();
    let owner = owner_project(repository, project_id);
    let resolved = resolve_customization(db, repository, paths, project_id);

    let (scope_name, owner_id, owner_name, owner_path, own_scope) = match &owner {
        Some((oid, name, ppath)) => (
            "project",
            Some(oid.as_str()),
            Some(name.as_str()),
            ppath.as_deref(),
            store.projects.get(oid).cloned().unwrap_or_default(),
        ),
        None => ("allProjects", None, None, None, store.all_projects.clone()),
    };

    let files_dir = scope_files_dir(paths, owner_path);
    let files_exist = files_dir.is_dir();
    let mut existing_files = Vec::new();
    if files_exist {
        for name in ["coordinator.md", "worker.md", "extra.md"] {
            if files_dir.join(name).is_file() {
                existing_files.push(name);
            }
        }
    }

    let effective_preview = match resolved.mode {
        CoordinatorMode::Custom => compose_custom_coordinator_guide(&resolved),
        CoordinatorMode::Ghostex => {
            if resolved.extra_rules.is_empty()
                || effective_ghostex_guide.contains(&resolved.extra_rules)
            {
                effective_ghostex_guide.to_string()
            } else {
                format!(
                    "{}\n\n## Project extra rules\n\n{}",
                    effective_ghostex_guide.trim_end(),
                    resolved.extra_rules
                )
            }
        }
    };
    let word_count = effective_preview.split_whitespace().count();
    let char_count = effective_preview.chars().count();

    let mut customized_projects: Vec<String> = store
        .projects
        .iter()
        .filter(|(_, s)| !s.is_empty())
        .map(|(k, _)| k.clone())
        .collect();
    for pid in &playbooks.project_section_override_ids {
        if !customized_projects.iter().any(|existing| existing == pid) {
            customized_projects.push(pid.clone());
        }
    }
    customized_projects.sort();

    let own_extra_rules = own_scope
        .extra_rules
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_default();
    let effective_extra_rules = resolved.extra_rules.as_str();

    json!({
        "scope": scope_name,
        "projectId": owner_id,
        "projectName": owner_name,
        "customizedProjectIds": customized_projects,
        "mode": resolved.mode.as_str(),
        "inheritsMode": resolved.inherits_mode,
        "hasProjectOverrides": owner_id.is_some() && (!own_scope.is_empty() || owner_id.is_some_and(|id| playbooks.project_section_override_ids.iter().any(|p| p == id))),
        "customCoordinatorPrompt": own_scope.custom_coordinator_prompt.unwrap_or_default(),
        "effectiveCustomCoordinatorPrompt": resolved.custom_coordinator_prompt,
        "workerRules": own_scope.worker_rules.unwrap_or_default(),
        "effectiveWorkerRules": resolved.worker_rules,
        "extraRules": own_extra_rules,
        "effectiveExtraRules": effective_extra_rules,
        "guards": {
            "replyLengthCheck": resolved.reply_length_check,
            "replyMaxLines": resolved.reply_max_lines,
            "replyMaxChars": resolved.reply_max_chars,
            "reminders": resolved.reminders,
            "blockSubagents": resolved.block_subagents,
            "own": {
                "replyLengthCheck": own_scope.guards.reply_length_check,
                "replyMaxLines": own_scope.guards.reply_max_lines,
                "replyMaxChars": own_scope.guards.reply_max_chars,
                "reminders": own_scope.guards.reminders,
                "blockSubagents": own_scope.guards.block_subagents,
            },
        },
        "features": {
            "workItems": resolved.work_items,
            "inboxAndPages": resolved.inbox_and_pages,
            "autoHeal": resolved.auto_heal,
            "freshChatRollover": resolved.fresh_chat_rollover,
        },
        "files": {
            "dir": files_dir.display().to_string(),
            "enabled": own_scope.file_sync_enabled,
            "exists": files_exist,
            "files": existing_files,
        },
        "effectivePreview": effective_preview,
        "wordCount": word_count,
        "charCount": char_count,
        "summaryBadge": summary_badge(&store, playbooks),
        "starters": {
            "minimalCoordinator": MINIMAL_CUSTOM_COORDINATOR_STARTER,
            "minimalWorker": MINIMAL_CUSTOM_WORKER_STARTER,
        },
    })
}

/// Applies `params["customize"]` from `/api/setCoordinatorPlaybook`. Returns `(optional_global_extra_sync, optional_exported_dir)`.
pub fn apply_customize_update(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    customize: &Map<String, Value>,
    global_extra_fallback: &str,
) -> Result<(Option<String>, Option<String>, Option<String>), DomainStateError> {
    let scope_str = customize
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("allProjects");
    let target_project_raw = if scope_str == "allProjects" {
        None
    } else {
        customize
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let owner = owner_project(repository, target_project_raw);
    let target_owner_id = owner.as_ref().map(|(id, _, _)| id.clone());
    let target_project_path = owner.as_ref().and_then(|(_, _, p)| p.clone());

    let mut store = CustomizationStore::read(db)?;
    if customize.get("resetProjectScope").and_then(Value::as_bool) == Some(true) {
        if let Some(ref oid) = target_owner_id {
            store.projects.remove(oid);
            store.write(db)?;
        }
        return Ok((None, None, target_owner_id));
    }

    let is_global = target_owner_id.is_none();
    let scope = match target_owner_id.as_ref() {
        Some(oid) => store.projects.entry(oid.clone()).or_default(),
        None => &mut store.all_projects,
    };

    if let Some(mode_val) = customize.get("mode") {
        if mode_val.is_null() || mode_val.as_str() == Some("inherit") {
            scope.mode = None;
        } else if let Some(raw) = mode_val.as_str() {
            let parsed = CoordinatorMode::parse(raw).ok_or_else(|| {
                DomainStateError::bad_request(format!(
                    "Unknown coordinator mode \"{raw}\". Use ghostex or custom."
                ))
            })?;
            scope.mode = Some(parsed);
        }
    }

    if let Some(starter) = customize.get("starter").and_then(Value::as_str) {
        match starter {
            "minimal" => {
                scope.custom_coordinator_prompt =
                    Some(MINIMAL_CUSTOM_COORDINATOR_STARTER.to_string());
                if scope
                    .worker_rules
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    scope.worker_rules = Some(MINIMAL_CUSTOM_WORKER_STARTER.to_string());
                }
            }
            "copy-ghostex" => {
                scope.custom_coordinator_prompt = Some(coordinator_playbook().trim().to_string());
            }
            "blank" => {
                scope.custom_coordinator_prompt = None;
            }
            _ => {}
        }
    }

    if let Some(prompt) = customize
        .get("customCoordinatorPrompt")
        .and_then(Value::as_str)
    {
        let trimmed = prompt.trim();
        if trimmed.chars().count() > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(
                "Custom coordinator prompt exceeds the 100,000 character limit.",
            ));
        }
        scope.custom_coordinator_prompt = (!trimmed.is_empty()).then(|| trimmed.to_string());
    }

    if let Some(worker) = customize.get("workerRules").and_then(Value::as_str) {
        let trimmed = worker.trim();
        if trimmed.chars().count() > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(
                "Worker rules exceed the 100,000 character limit.",
            ));
        }
        scope.worker_rules = (!trimmed.is_empty()).then(|| trimmed.to_string());
    }

    let mut global_extra_sync = None;
    if let Some(extra) = customize.get("extraRules").and_then(Value::as_str) {
        let trimmed = extra.trim();
        if trimmed.chars().count() > COORDINATOR_PLAYBOOK_OVERRIDES_MAX_CHARS {
            return Err(DomainStateError::bad_request(
                "Extra rules exceed the 100,000 character limit.",
            ));
        }
        scope.extra_rules = (!trimmed.is_empty()).then(|| trimmed.to_string());
        if is_global {
            global_extra_sync = Some(trimmed.to_string());
        }
    }

    if let Some(guards) = customize.get("guards").and_then(Value::as_object) {
        if let Some(v) = guards.get("replyLengthCheck") {
            scope.guards.reply_length_check = v.as_bool();
        }
        if let Some(v) = guards.get("replyMaxLines") {
            scope.guards.reply_max_lines = v
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 1.0)
                .map(|n| n.round() as usize);
        }
        if let Some(v) = guards.get("replyMaxChars") {
            scope.guards.reply_max_chars = v
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 1.0)
                .map(|n| n.round() as usize);
        }
        if let Some(v) = guards.get("reminders") {
            scope.guards.reminders = v.as_bool();
        }
        if let Some(v) = guards.get("blockSubagents") {
            scope.guards.block_subagents = v.as_bool();
        }
    }

    if let Some(features) = customize.get("features").and_then(Value::as_object) {
        if let Some(v) = features.get("workItems") {
            scope.features.work_items = v.as_bool();
        }
        if let Some(v) = features.get("inboxAndPages") {
            scope.features.inbox_and_pages = v.as_bool();
        }
        if let Some(v) = features.get("autoHeal") {
            scope.features.auto_heal = v.as_bool();
        }
        if let Some(v) = features.get("freshChatRollover") {
            scope.features.fresh_chat_rollover = v.as_bool();
        }
    }

    let mut exported_dir = None;
    if customize.get("exportFiles").and_then(Value::as_bool) == Some(true) {
        let (dir, _) = export_scope_files(
            paths,
            target_project_path.as_deref(),
            scope,
            if is_global { global_extra_fallback } else { "" },
        )?;
        exported_dir = Some(dir.display().to_string());
    } else if customize.get("syncFromFiles").and_then(Value::as_bool) == Some(true) {
        let dir = scope_files_dir(paths, target_project_path.as_deref());
        // Force a fresh disk pull even if timestamps match.
        scope.files_synced_at_ms = 0;
        let _ = overlay_disk_files(scope, &dir);
        if is_global {
            if let Some(ref extra) = scope.extra_rules {
                global_extra_sync = Some(extra.clone());
            }
        }
    }

    scope.updated_at = now_iso();
    if let Some(ref oid) = target_owner_id {
        if store
            .projects
            .get(oid)
            .is_some_and(ScopeCustomization::is_empty)
        {
            store.projects.remove(oid);
        }
    }
    store.write(db)?;
    Ok((global_extra_sync, exported_dir, target_owner_id))
}

/// Convenience helper for `question_ping.rs` / launch hooks: whether built-in subagent tools
/// should be blocked for a coordinator in `project_id`.
pub fn coordinator_blocks_subagents(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> bool {
    if cfg!(test) {
        return true;
    }
    resolve_customization(repository.connection(), repository, paths, Some(project_id))
        .block_subagents
}

/// Convenience helper for `coordinator_runtime.rs`: whether stall/idle auto-heal nudges are
/// enabled for a coordinator in `project_id`.
pub fn coordinator_auto_heal_enabled(
    paths: &GxserverPaths,
    repository: &DomainRepository<'_>,
    project_id: &str,
) -> bool {
    if cfg!(test) {
        return true;
    }
    resolve_customization(repository.connection(), repository, paths, Some(project_id)).auto_heal
}
