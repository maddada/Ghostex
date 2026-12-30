//! Read-only safe disk cleanup preview linking threads/sessions to worktrees, local branches,
//! scratch outputs, declared rebuildable caches, and backups/databases (GitHub #1604).
//!
//! Never deletes user data or remote branches. Rechecks active sessions and processes, scheduled
//! jobs, open approvals and waits, offline hosts, cloud placeholders, dirty/untracked/hidden
//! files, stashes, Live page dependencies, exact-tip merge evidence (including squash merges),
//! authoritative databases, and verified restore backups.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::grants::read_policy;
use super::guards::{
    inspect_git_worktree_merge_evidence, inspect_path_cloud_and_process_guards,
    inspect_session_protection, live_page_dependencies_in_path,
};
use crate::coordinators::now_iso;
use crate::domain::{DomainRepository, DomainStateError};
use crate::ids::create_global_session_ref;
use crate::server::AppState;
use crate::worktree_sessions::is_managed_worktree_branch;

/// Explicitly declared rebuildable cache folder names that may be previewed for reclamation.
/// Tool-owned databases, user documents, and unknown folders are NEVER in this list.
const DECLARED_REBUILDABLE_CACHES: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".venv",
    "__pycache__",
    ".turbo",
    ".pytest_cache",
    "coverage",
    ".cache",
    ".zig-cache",
    "zig-cache",
    "DerivedData",
];

const DB_EXTENSIONS: &[&str] = &["db", "sqlite", "sqlite3", "duckdb", "lancedb", "mdb", "ldb"];

fn estimate_dir_bytes(path: &Path, budget: Duration) -> (u64, bool) {
    let started = Instant::now();
    let mut total = 0u64;
    let mut truncated = false;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, false);
    };
    if meta.is_file() {
        return (meta.len(), false);
    }
    if meta.file_type().is_symlink() {
        return (0, false);
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if started.elapsed() > budget {
            truncated = true;
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if started.elapsed() > budget {
                truncated = true;
                break;
            }
            let p = entry.path();
            let Ok(m) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                total = total.saturating_add(m.len());
            }
        }
    }
    (total, truncated)
}

// A file header is not a restore check. Open only a standalone SQLite
// snapshot, without journal recovery, locks, writes or sidecars.
fn is_valid_sqlite_backup(path: &Path) -> bool {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() >= 512)
        || !inspect_path_cloud_and_process_guards(path).0.is_empty()
    {
        return false;
    }
    let Some(raw) = path.to_str() else {
        return false;
    };
    if ["-wal", "-shm", "-journal"]
        .iter()
        .any(|s| Path::new(&format!("{raw}{s}")).exists())
    {
        return false;
    }
    let Ok(mut uri) = url::Url::from_file_path(path) else {
        return false;
    };
    uri.set_query(Some("immutable=1&mode=ro"));
    use rusqlite::{Connection, OpenFlags};
    let Ok(backup) = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) else {
        return false;
    };
    backup.query_row("SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name IN ('projects','sessions','schema_migrations','metadata')",[],|r|r.get::<_,i64>(0)).ok()==Some(4)
        && backup.query_row("PRAGMA quick_check(1)",[],|r|r.get::<_,String>(0)).is_ok_and(|s|s=="ok")
}

fn mtime_age_days(path: &Path) -> Option<u64> {
    let mtime = std::fs::metadata(path).ok()?.modified().ok()?;
    let elapsed = SystemTime::now().duration_since(mtime).ok()?;
    Some(elapsed.as_secs() / 86_400)
}

fn retention_date_from_mtime(path: &Path, retention_days: u32) -> String {
    let base = std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(chrono::DateTime::<chrono::Utc>::from)
        .unwrap_or_else(chrono::Utc::now);
    (base + chrono::Duration::days(retention_days as i64))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn list_git_worktrees(repo_path: &Path) -> Vec<(PathBuf, Option<String>)> {
    let output = crate::platform::git_program::git_command(
        repo_path,
        &["--no-optional-locks", "worktree", "list", "--porcelain"],
    )
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null())
    .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut results = Vec::new();
    let mut cur_path: Option<PathBuf> = None;
    let mut cur_branch: Option<String> = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(prev) = cur_path.take() {
                results.push((prev, cur_branch.take()));
            }
            cur_path = Some(PathBuf::from(p.trim()));
        } else if let Some(b) = line.strip_prefix("branch ") {
            cur_branch = Some(
                b.trim()
                    .strip_prefix("refs/heads/")
                    .unwrap_or(b.trim())
                    .to_string(),
            );
        } else if line.trim().is_empty() {
            if let Some(prev) = cur_path.take() {
                results.push((prev, cur_branch.take()));
            }
        }
    }
    if let Some(prev) = cur_path.take() {
        results.push((prev, cur_branch.take()));
    }
    results
}

/// Produces a strictly read-only disk cleanup preview for projects, worktrees, branches,
/// scratch paths, rebuildable caches, backups, authoritative databases, and remote hosts.
pub(crate) fn preview_disk_cleanup(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    let project_filter = params
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let include_backups = params
        .get("includeBackups")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let policy = read_policy(db);
    let now = now_iso();
    let server_id = state.metadata.server_id.as_str();

    let projects = repository.list_projects()?;
    let all_sessions = repository.list_sessions(None)?;

    // Index sessions by normalized cwd so every worktree/folder knows every session referencing it.
    let mut sessions_by_cwd: HashMap<String, Vec<&Value>> = HashMap::new();
    for s in &all_sessions {
        if let Some(cwd) = s
            .get("cwd")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            let norm = Path::new(cwd)
                .canonicalize()
                .unwrap_or_else(|_| PathBuf::from(cwd))
                .to_string_lossy()
                .to_string();
            sessions_by_cwd.entry(norm).or_default().push(s);
        }
    }

    let mut items: Vec<Value> = Vec::new();
    let mut seen_paths: HashSet<String> = HashSet::new();

    // 1. Inspect project worktrees, local branches, rebuildable caches, and third-party DBs.
    for project in &projects {
        let pid = project
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(ref pf) = project_filter {
            if pid != pf {
                continue;
            }
        }
        let Some(p_path_str) = project
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let project_path = PathBuf::from(p_path_str);
        let project_canon = project_path
            .canonicalize()
            .unwrap_or_else(|_| project_path.clone());

        // Check registered worktree projects (`projects.worktreeJson`) + git worktree list.
        let mut candidate_worktrees: Vec<(PathBuf, Option<String>, Option<PathBuf>)> = Vec::new();
        if let Some(wt) = project.get("worktree").and_then(Value::as_object) {
            let parent = wt
                .get("parentProjectPath")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let branch = wt.get("branch").and_then(Value::as_str).map(str::to_string);
            candidate_worktrees.push((project_path.clone(), branch, parent));
        } else if project_path.join(".git").exists() {
            for (wt_path, wt_branch) in list_git_worktrees(&project_path) {
                let wt_canon = wt_path.canonicalize().unwrap_or_else(|_| wt_path.clone());
                if wt_canon == project_canon {
                    continue; // never propose deleting the main project checkout
                }
                candidate_worktrees.push((wt_path, wt_branch, Some(project_path.clone())));
            }
        }

        // Also inspect session-attribute worktrees (`runtimeSettings.worktreeSession`) under this project.
        for s in &all_sessions {
            if s.get("projectId").and_then(Value::as_str) != Some(pid) {
                continue;
            }
            if let Some(ws) = s
                .pointer("/runtimeSettings/worktreeSession")
                .and_then(Value::as_object)
            {
                if let Some(wp) = ws
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                {
                    let branch = ws.get("branch").and_then(Value::as_str).map(str::to_string);
                    candidate_worktrees.push((
                        PathBuf::from(wp),
                        branch,
                        Some(project_path.clone()),
                    ));
                }
            }
        }

        for (wt_path, wt_branch, repo_root) in candidate_worktrees {
            let norm = wt_path
                .canonicalize()
                .unwrap_or_else(|_| wt_path.clone())
                .to_string_lossy()
                .to_string();
            if !seen_paths.insert(norm.clone()) {
                continue;
            }
            let (est_bytes, size_truncated) =
                estimate_dir_bytes(&wt_path, Duration::from_millis(500));
            let (mut reasons, mut deps) = inspect_path_cloud_and_process_guards(&wt_path);
            let live_pages = live_page_dependencies_in_path(&state.paths.root_dir, &wt_path);
            if !live_pages.is_empty() {
                reasons.push("livePageDependency".to_string());
                deps.extend(live_pages);
            }

            // Link to owning/using sessions and check live session guards.
            let mut linked_threads = Vec::new();
            if let Some(sess_list) = sessions_by_cwd.get(&norm) {
                for s in sess_list {
                    let spid = s
                        .get("projectId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let ssid = s
                        .get("sessionId")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let sref = create_global_session_ref(server_id, spid, ssid);
                    linked_threads.push(sref.clone());
                    let lc = crate::presentation::effective_lifecycle_state(s);
                    if lc != "stopped" {
                        let prot = inspect_session_protection(state, db, repository, s, &now);
                        if !prot.eligible {
                            reasons.push("linkedSessionProtected".to_string());
                            deps.push(format!("session:{sref}:{}", prot.reasons.join(",")));
                        } else {
                            reasons.push("linkedSessionStillOpen".to_string());
                            deps.push(format!("session:{sref}:archiveFirst"));
                        }
                    }
                }
            }

            if mtime_age_days(&wt_path).unwrap_or(0) < policy.scratch_retention_days as u64 {
                reasons.push("withinRetentionWindow".into());
            }
            if size_truncated {
                reasons.push("incompleteScan".into());
            }
            let merge_ev = if wt_path.exists()
                && !reasons
                    .iter()
                    .any(|r| r.contains("cloud") || r == "symbolicLink")
            {
                Some(inspect_git_worktree_merge_evidence(
                    &wt_path,
                    repo_root.as_deref(),
                    None,
                ))
            } else {
                reasons.push("pathMissingOrOfflineMount".to_string());
                None
            };
            if let Some(ref ev) = merge_ev {
                reasons.extend(ev.reasons.clone());
            }

            if !merge_ev
                .as_ref()
                .and_then(|e| e.branch.as_deref())
                .is_some_and(is_managed_worktree_branch)
            {
                reasons.push("unmanagedOrDetachedBranch".into());
            }
            // Deduplicate reasons.
            let mut rseen = HashSet::new();
            reasons.retain(|r| rseen.insert(r.clone()));

            let status = if reasons.iter().any(|r| {
                matches!(
                    r.as_str(),
                    "cloudPlaceholder"
                        | "cloudSyncRoot"
                        | "cloudPlaceholderCheckTimedOut"
                        | "activeProcessUsingPath"
                        | "processScanTimedOut"
                        | "livePageDependency"
                        | "linkedSessionProtected"
                        | "uncommittedOrUntrackedWork"
                        | "ignoredOrHiddenAssets"
                        | "hiddenWorkCheckFailed"
                        | "gitStashPresent"
                        | "populatedSubmodules"
                        | "worktreeLocked"
                        | "unmergedWork"
                )
            }) {
                "protected"
            } else if !reasons.is_empty() {
                "held"
            } else {
                "eligible"
            };

            let branch_name = merge_ev
                .as_ref()
                .and_then(|e| e.branch.clone())
                .or(wt_branch);
            let managed_branch = branch_name
                .as_deref()
                .is_some_and(is_managed_worktree_branch);

            items.push(json!({
                "id": format!("worktree:{norm}"),
                "category": "worktree",
                "path": wt_path.display().to_string(),
                "projectId": pid,
                "linkedThreads": linked_threads,
                "branch": branch_name,
                "managedLocalBranch": managed_branch,
                "remoteBranchDeletionAllowed": false,
                "tipOid": merge_ev.as_ref().and_then(|e| e.tip_oid.clone()),
                "mergeEvidence": merge_ev,
                "status": status,
                "reasons": if reasons.is_empty() { vec!["mergedCleanWorktree".to_string()] } else { reasons },
                "dependencies": deps,
                "estimatedBytes": est_bytes,
                "sizeEstimateTruncated": size_truncated,
                "retentionUntil": retention_date_from_mtime(&wt_path, policy.scratch_retention_days),
                "requiresExplicitApproval": true,
                "autoCleanupOptIn": false,
            }));

            // Inspect declared rebuildable caches & any third-party DBs directly inside this worktree.
            if wt_path.exists() && !wt_path.is_symlink() && status != "protected" {
                for cache_name in DECLARED_REBUILDABLE_CACHES {
                    let cpath = wt_path.join(cache_name);
                    if !cpath.exists() || cpath.is_symlink() {
                        continue;
                    }
                    let cnorm = cpath
                        .canonicalize()
                        .unwrap_or_else(|_| cpath.clone())
                        .to_string_lossy()
                        .to_string();
                    if !seen_paths.insert(cnorm.clone()) {
                        continue;
                    }
                    let (cbytes, ctrunc) = estimate_dir_bytes(&cpath, Duration::from_millis(300));
                    let (mut creasons, cdeps) = inspect_path_cloud_and_process_guards(&cpath);
                    if !linked_threads.is_empty() {
                        creasons.push("linkedWorktree".into());
                    }
                    if ctrunc {
                        creasons.push("incompleteScan".into());
                    }
                    if !live_page_dependencies_in_path(&state.paths.root_dir, &cpath).is_empty() {
                        creasons.push("livePageDependency".into());
                    }
                    if status == "eligible" {
                        creasons.push("includedInParentEstimate".into());
                    } else {
                        creasons.push("parentWorktreeHeld".into());
                    }
                    let age = mtime_age_days(&cpath).unwrap_or(0);
                    let past_retention = age >= policy.cache_retention_days as u64;
                    if !past_retention {
                        creasons.push("withinRetentionWindow".to_string());
                    }
                    let cstatus = if creasons.iter().any(|r| {
                        r.contains("cloud") || r.contains("Process") || r.contains("TimedOut")
                    }) {
                        "protected"
                    } else if !creasons.is_empty() {
                        "held"
                    } else {
                        "eligible"
                    };
                    items.push(json!({
                        "id": format!("cache:{cnorm}"),
                        "category": "rebuildable_cache",
                        "path": cpath.display().to_string(),
                        "projectId": pid,
                        "declaredCache": cache_name,
                        "status": cstatus,
                        "reasons": if creasons.is_empty() { vec!["declaredRebuildableCachePastRetention".to_string()] } else { creasons },
                        "dependencies": cdeps,
                        "estimatedBytes": cbytes,
                        "sizeEstimateTruncated": ctrunc,
                        "retentionUntil": retention_date_from_mtime(&cpath, policy.cache_retention_days),
                        "requiresExplicitApproval": false,
                        "autoCleanupOptIn": policy.auto_cleanup_categories.iter().any(|c| c == "rebuildable_cache"),
                    }));
                }
            }
            if merge_ev.is_some() && wt_path.is_dir() && !wt_path.is_symlink() {
                scan_tool_databases_in_dir(&wt_path, pid, &mut seen_paths, &mut items);
            }
        }
    }

    // 2. Authoritative database & backups (always preserve live DB + at least one verified restore copy).
    if include_backups {
        let db_path = &state.paths.state_db_file;
        let db_bytes = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
        items.push(json!({
            "id": format!("database:{}", db_path.display()),
            "category": "authoritative_database",
            "path": db_path.display().to_string(),
            "status": "protected",
            "reasons": ["authoritativeDatabase"],
            "dependencies": ["gxserver:state.db"],
            "estimatedBytes": db_bytes,
            "sizeEstimateTruncated": false,
            "requiresExplicitApproval": true,
            "autoCleanupOptIn": false,
        }));

        let mut backup_files: Vec<(PathBuf, SystemTime, u64, bool)> = Vec::new();
        for backups_dir in [
            state.paths.root_dir.join("backups"),
            state
                .paths
                .root_dir
                .parent()
                .unwrap_or(&state.paths.root_dir)
                .join("backups"),
        ] {
            if backups_dir.is_symlink() {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&backups_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if let Ok(meta) = std::fs::symlink_metadata(&p) {
                        if meta.is_file() {
                            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                            let valid_restore = is_valid_sqlite_backup(&p);
                            backup_files.push((p, mtime, meta.len(), valid_restore));
                        }
                    }
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(&state.paths.root_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if name_str.starts_with("state.db.bak") || name_str.starts_with("state.db.before-")
                {
                    if let Ok(meta) = std::fs::symlink_metadata(&p) {
                        if meta.is_file() {
                            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                            let valid_restore = is_valid_sqlite_backup(&p);
                            backup_files.push((p, mtime, meta.len(), valid_restore));
                        }
                    }
                }
            }
        }
        // Sort newest first; ALWAYS protect the newest verified restore copy!
        backup_files.sort_by(|a, b| b.1.cmp(&a.1));
        let mut kept_verified_copy = false;
        for (bpath, _mtime, bytes, valid_restore) in backup_files {
            let age = mtime_age_days(&bpath).unwrap_or(0);
            let mut reasons = Vec::new();
            let status = if !valid_restore {
                reasons.push("unverifiedBackup".to_string());
                "protected"
            } else if !kept_verified_copy {
                kept_verified_copy = true;
                reasons.push("verifiedRestoreCopy".to_string());
                "protected"
            } else if age < policy.backup_retention_days as u64 {
                reasons.push("currentBackupWithinRetention".to_string());
                "protected"
            } else {
                // Only reached for verified copies past retention once a newer verified restore
                // copy has already been protected above.
                reasons.push("expiredBackupPastRetention".to_string());
                "eligible"
            };
            items.push(json!({
                "id": format!("backup:{}", bpath.display()),
                "category": "backup",
                "path": bpath.display().to_string(),
                "validSqliteRestoreCopy": valid_restore,
                "status": status,
                "reasons": reasons,
                "dependencies": ["gxserver:backups"],
                "estimatedBytes": bytes,
                "sizeEstimateTruncated": false,
                "retentionUntil": retention_date_from_mtime(&bpath, policy.backup_retention_days),
                "requiresExplicitApproval": true,
                "autoCleanupOptIn": false,
            }));
        }
    }

    // 3. Use the same grants as the thread. The stored envelope includes
    // the coordinator that handed over each path, which can change on transfer.
    let mut scratch = std::collections::BTreeMap::<PathBuf, Vec<String>>::new();
    let mut in_scope = HashSet::new();
    for thread in crate::coordinators::list_threads(db)? {
        let thread_ref =
            create_global_session_ref(server_id, &thread.project_id, &thread.session_id);
        for grant in crate::coordinators::read_grants(db, &thread.project_id, &thread.session_id) {
            // Only show this project's grant paths, but protect a worktree
            // referenced by a different project's thread too.
            if project_filter
                .as_ref()
                .is_none_or(|id| id == &thread.project_id)
            {
                in_scope.insert(grant.path.clone());
            }
            let owners = scratch.entry(grant.path).or_default();
            if !owners.contains(&thread_ref) {
                owners.push(thread_ref.clone());
            }
        }
    }
    // A database or backup already has a more specific row. Attach the
    // read-grant dependency below without adding a second scratch estimate.
    seen_paths.extend(
        items
            .iter()
            .filter_map(|item| item["path"].as_str().map(str::to_owned)),
    );
    let scan_started = Instant::now();
    for (p, owners) in &scratch {
        if !in_scope.contains(p) {
            continue;
        }
        let norm = p.to_string_lossy().to_string();
        if !seen_paths.insert(norm.clone()) {
            continue;
        }
        // Never traverse a replacement link, or classify files handed to a
        // thread as disposable just because its scratch retention has elapsed.
        let mut reasons = vec!["requiresScratchOwnershipEvidence".to_string()];
        let mut deps = Vec::new();
        let mut bytes = 0;
        let mut trunc = true;
        let mut retention = None;
        if scan_started.elapsed() > Duration::from_secs(5) {
            reasons.push("scratchScanTimedOut".into());
        } else if p.ancestors().any(|part| part.is_symlink()) {
            reasons.push("symbolicLink".into());
        } else if !p.exists() {
            reasons.push("pathMissingOrOfflineMount".into());
        } else {
            let (guards, links) = inspect_path_cloud_and_process_guards(p);
            reasons.extend(guards);
            deps.extend(links);
            let pages = live_page_dependencies_in_path(&state.paths.root_dir, p);
            if !pages.is_empty() {
                reasons.push("livePageDependency".into());
                deps.extend(pages);
            }
            if !reasons.iter().any(|r| r.contains("cloud")) {
                (bytes, trunc) = estimate_dir_bytes(p, Duration::from_millis(250));
                if trunc {
                    reasons.push("incompleteScan".into());
                }
            }
            if mtime_age_days(p).unwrap_or(0) < policy.scratch_retention_days as u64 {
                reasons.push("withinRetentionWindow".into());
            }
            retention = Some(retention_date_from_mtime(p, policy.scratch_retention_days));
        }
        items.push(json!({
            "id": format!("scratch:{norm}"),
            "category": "expired_scratch",
            "path": norm,
            "linkedThreads": owners,
            "status": "protected",
            "reasons": reasons,
            "dependencies": deps,
            "estimatedBytes": bytes,
            "sizeEstimateTruncated": trunc,
            "retentionUntil": retention,
            "requiresExplicitApproval": true,
            "autoCleanupOptIn": false,
        }));
    }

    // 4. Surface offline remote peers' threads as `held` (`offlineHost`) so they are never misclassified.
    {
        let mut stmt = db
            .prepare(
                "SELECT serverId, projectId, sessionId, title, lastState FROM coordinator_remote_threads \
                 WHERE resolvedAt IS NULL",
            )
            .ok();
        if let Some(ref mut s) = stmt {
            if let Ok(rows) = s.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            }) {
                for (r_server, r_proj, r_sess, r_title, last_state) in rows.flatten() {
                    let connected = crate::connected_computers::find(&r_server).is_some();
                    if !connected || last_state.as_deref() == Some("unreachable") {
                        let r_ref = create_global_session_ref(&r_server, &r_proj, &r_sess);
                        items.push(json!({
                            "id": format!("remote:{r_ref}"),
                            "category": "remote_thread",
                            "path": r_ref,
                            "title": r_title,
                            "serverId": r_server,
                            "status": "held",
                            "reasons": ["offlineHost"],
                            "dependencies": [format!("computer:{r_server}")],
                            "estimatedBytes": 0,
                            "sizeEstimateTruncated": false,
                            "requiresExplicitApproval": true,
                            "autoCleanupOptIn": false,
                        }));
                    }
                }
            }
        }
    }

    // A thread can be using a file inside an otherwise reclaimable
    // worktree or backup even when its working directory is elsewhere.
    for item in &mut items {
        if item["category"] == "expired_scratch" {
            continue;
        }
        let Some(path) = item.get("path").and_then(Value::as_str).map(PathBuf::from) else {
            continue;
        };
        for (grant, owners) in &scratch {
            if grant.starts_with(&path) || path.starts_with(grant) {
                item["status"] = json!("protected");
                item["autoCleanupOptIn"] = json!(false);
                if let Some(reasons) = item["reasons"].as_array_mut() {
                    if !reasons.iter().any(|r| r == "activeReadGrant") {
                        reasons.push(json!("activeReadGrant"));
                    }
                }
                if let Some(deps) = item["dependencies"].as_array_mut() {
                    for owner in owners {
                        let key = json!(format!("session:{owner}"));
                        if !deps.contains(&key) {
                            deps.push(key);
                        }
                    }
                }
            }
        }
    }

    // A brief and its containing folder can both be granted. Keep their
    // dependency rows but count each complete directory estimate only once.
    let complete: HashSet<PathBuf> = items
        .iter()
        .filter(|item| {
            item["sizeEstimateTruncated"] == false
                && item["estimatedBytes"].as_u64().unwrap_or(0) > 0
        })
        .filter_map(|item| item["path"].as_str().map(PathBuf::from))
        .collect();
    let mut eligible_bytes = 0u64;
    let mut held_bytes = 0u64;
    let mut protected_bytes = 0u64;
    let mut eligible_count = 0usize;
    let mut held_count = 0usize;
    let mut protected_count = 0usize;
    for item in &mut items {
        let covered = item["path"].as_str().is_some_and(|raw| {
            Path::new(raw)
                .ancestors()
                .skip(1)
                .any(|parent| complete.contains(parent))
        });
        let b = if covered {
            item["includedInParentEstimate"] = json!(true);
            0
        } else {
            item["estimatedBytes"].as_u64().unwrap_or(0)
        };
        match item
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("protected")
        {
            "eligible" => {
                eligible_count += 1;
                eligible_bytes = eligible_bytes.saturating_add(b);
            }
            "held" => {
                held_count += 1;
                held_bytes = held_bytes.saturating_add(b);
            }
            _ => {
                protected_count += 1;
                protected_bytes = protected_bytes.saturating_add(b);
            }
        }
    }

    Ok(json!({
        "dryRun": true,
        "previewOnly": true,
        "counts": {
            "eligible": eligible_count,
            "held": held_count,
            "protected": protected_count,
        },
        "estimatedRecoverableBytes": eligible_bytes,
        "heldBytes": held_bytes,
        "protectedBytes": protected_bytes,
        "policy": policy,
        "items": items,
    }))
}

fn scan_tool_databases_in_dir(
    dir: &Path,
    project_id: &str,
    seen_paths: &mut HashSet<String>,
    items: &mut Vec<Value>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        if !ext.as_deref().is_some_and(|e| DB_EXTENSIONS.contains(&e)) {
            continue;
        }
        let norm = p
            .canonicalize()
            .unwrap_or_else(|_| p.clone())
            .to_string_lossy()
            .to_string();
        if !seen_paths.insert(norm.clone()) {
            continue;
        }
        let (bytes, trunc) = estimate_dir_bytes(&p, Duration::from_millis(200));
        items.push(json!({
            "id": format!("database:{norm}"),
            "category": "authoritative_database",
            "path": p.display().to_string(),
            "projectId": project_id,
            "status": "protected",
            "reasons": ["authoritativeDatabase", "toolOwnedDatabaseRequiresOwnRule"],
            "dependencies": ["toolDatabase"],
            "estimatedBytes": bytes,
            "sizeEstimateTruncated": trunc,
            "requiresExplicitApproval": true,
            "autoCleanupOptIn": false,
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_valid_sqlite_backup(path: &Path, age_days: u64) {
        {
            let conn = Connection::open(path).expect("create sqlite backup");
            conn.execute_batch(
                "PRAGMA journal_mode = DELETE;\
                 CREATE TABLE projects (id TEXT);\
                 CREATE TABLE sessions (id TEXT);\
                 CREATE TABLE schema_migrations (id TEXT);\
                 CREATE TABLE metadata (key TEXT);",
            )
            .expect("seed backup schema");
        }
        set_age_days(path, age_days);
    }

    fn write_unverified_backup(path: &Path, age_days: u64) {
        std::fs::write(path, vec![b'x'; 1024]).expect("write unverified backup");
        set_age_days(path, age_days);
    }

    fn set_age_days(path: &Path, age_days: u64) {
        let target = SystemTime::now() - Duration::from_secs(age_days * 86_400 + 3_600);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open for mtime");
        file.set_modified(target).expect("set mtime");
    }

    fn backup_item<'a>(preview: &'a Value, path: &Path) -> &'a Value {
        let target = path.display().to_string();
        preview["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|item| item["category"] == "backup" && item["path"] == target)
            .unwrap_or_else(|| panic!("missing backup item for {target}: {preview}"))
    }

    #[test]
    fn backup_preview_protects_unverified_and_newest_verified_copy() {
        let temp = tempfile::tempdir().expect("tempdir");
        // Nested root so both `root_dir/backups` and `root_dir.parent()/backups` stay inside temp.
        let root = temp.path().join("gx");
        let paths = crate::paths::get_gxserver_paths(Some(root));
        std::fs::create_dir_all(paths.config_file.parent().expect("config dir")).expect("mkdir");
        let backups_dir = paths.root_dir.join("backups");
        std::fs::create_dir_all(&backups_dir).expect("backups dir");

        let state = crate::server::tests::helpers::test_app_state(paths);
        let db = crate::storage::open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());

        // Only one old verified backup and one old unverified file: both must stay protected.
        let unverified_old = backups_dir.join("unverified-old.db");
        let valid_old = backups_dir.join("valid-old.db");
        write_unverified_backup(&unverified_old, 60);
        write_valid_sqlite_backup(&valid_old, 45);

        let first = preview_disk_cleanup(&state, &db, &repository, &Map::new()).expect("preview 1");
        assert_eq!(first["counts"]["eligible"], 0);
        assert_eq!(first["estimatedRecoverableBytes"], 0);
        let u_old = backup_item(&first, &unverified_old);
        assert_eq!(u_old["status"], "protected");
        assert_eq!(u_old["reasons"], json!(["unverifiedBackup"]));
        let v_old = backup_item(&first, &valid_old);
        assert_eq!(v_old["status"], "protected");
        assert_eq!(v_old["reasons"], json!(["verifiedRestoreCopy"]));

        // Adding a newer unverified file, a newer verified copy, and an in-retention verified copy:
        // only the older verified copy past retention becomes eligible.
        let unverified_new = backups_dir.join("unverified-new.db");
        let valid_newest = backups_dir.join("valid-newest.db");
        let valid_recent = backups_dir.join("valid-recent.db");
        write_unverified_backup(&unverified_new, 1);
        write_valid_sqlite_backup(&valid_newest, 2);
        write_valid_sqlite_backup(&valid_recent, 5);

        let second =
            preview_disk_cleanup(&state, &db, &repository, &Map::new()).expect("preview 2");
        assert_eq!(second["counts"]["eligible"], 1);
        let expected_bytes = std::fs::metadata(&valid_old).expect("meta").len();
        assert_eq!(second["estimatedRecoverableBytes"], expected_bytes);
        assert_eq!(
            backup_item(&second, &unverified_new)["reasons"],
            json!(["unverifiedBackup"])
        );
        assert_eq!(backup_item(&second, &unverified_new)["status"], "protected");
        assert_eq!(
            backup_item(&second, &valid_newest)["reasons"],
            json!(["verifiedRestoreCopy"])
        );
        assert_eq!(backup_item(&second, &valid_newest)["status"], "protected");
        assert_eq!(
            backup_item(&second, &valid_recent)["reasons"],
            json!(["currentBackupWithinRetention"])
        );
        assert_eq!(backup_item(&second, &valid_recent)["status"], "protected");
        assert_eq!(
            backup_item(&second, &valid_old)["reasons"],
            json!(["expiredBackupPastRetention"])
        );
        assert_eq!(backup_item(&second, &valid_old)["status"], "eligible");
        assert_eq!(
            backup_item(&second, &unverified_old)["reasons"],
            json!(["unverifiedBackup"])
        );
        assert_eq!(backup_item(&second, &unverified_old)["status"], "protected");
    }
}
