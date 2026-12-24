//! Shared live-dependency and safety guards used by both finished-chat archiving and read-only
//! disk cleanup preview (GitHub #1604).
//!
//! CDXC:Coordinators 2026-12-13 WHY:
//! GitHub #1604 reported finished chats still holding merge slots, QA servers, parked follow-ups,
//! scheduled automations, or pending decisions, as well as a disk audit misclassifying 73 cloud
//! placeholders as broken folders. Every archive or disk cleanup decision runs fresh checks here
//! and fails closed whenever a dependency cannot be proven safe.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::coordinators::{
    is_session_retired_owner, list_open_coming_pages, list_threads_for, list_work_items,
    read_thread, roles_pointing_at_target, session_in_active_handoff,
};
use crate::domain::DomainRepository;
use crate::presentation::{
    effective_lifecycle_state, presentation_activity, session_background_work_detected_at,
};
use crate::project_folder_move::{first_placeholder, processes_using, sync_root_of};
use crate::server::AppState;
use crate::worktree_sessions::{
    worktree_has_populated_submodules, worktree_hidden_work, worktree_is_locked,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProtectionReport {
    pub eligible: bool,
    pub status: String, // "eligible" | "held" | "protected"
    pub category: String,
    pub bot_id: Option<String>,
    pub opened_by: Option<String>,
    pub reasons: Vec<String>,
    pub dependencies: Vec<String>,
}

/// Fresh merge evidence for an exact branch tip (strictly read-only; zero writes to `.git`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeEvidence {
    pub branch: Option<String>,
    pub tip_oid: Option<String>,
    pub base_ref: Option<String>,
    pub merged: bool,
    pub method: String,
    pub matched_commit: Option<String>,
    pub dirty_or_untracked: bool,
    pub hidden_assets: Vec<String>,
    pub has_stashes: bool,
    pub has_populated_submodules: bool,
    pub is_locked: bool,
    pub reasons: Vec<String>,
}

/// Inspects every live dependency on `session` fresh before considering it eligible for archive.
pub(crate) fn inspect_session_protection(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    session: &Value,
    now_iso: &str,
) -> SessionProtectionReport {
    let project_id = session
        .get("projectId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let session_id = session
        .get("sessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let key = (project_id.to_string(), session_id.to_string());
    let session_key_str = format!("{project_id}:{session_id}");
    let lifecycle = effective_lifecycle_state(session);

    let gbot_info = crate::gbots::chat_of(session);
    let bot_id = gbot_info.map(|(b, _)| b.to_string());
    let opened_by = gbot_info.map(|(_, o)| o.to_string());
    let retired = is_session_retired_owner(db, &key);
    let thread_row = read_thread(db, project_id, session_id).ok().flatten();

    let category = if opened_by
        .as_deref()
        .is_some_and(|o| o.starts_with("routine:"))
    {
        "gbot_routine_chats".to_string()
    } else if retired {
        "retired_backups".to_string()
    } else if thread_row.is_some()
        || opened_by.as_deref() == Some("chief")
        || opened_by
            .as_deref()
            .is_some_and(|o| o.starts_with("bot:") || o == "coordinator")
    {
        "finished_team_chats".to_string()
    } else {
        "user_chat".to_string()
    };

    let mut protected_reasons: Vec<String> = Vec::new();
    let mut held_reasons: Vec<String> = Vec::new();
    let mut dependencies: Vec<String> = Vec::new();
    if crate::coordinators::task_wait::detail(project_id, session_id).is_some() {
        protected_reasons.push("activeTaskWait".into());
    }

    // Never close a process based only on an idle snapshot. Sleeping sessions
    // retain their chat and do not require terminating a provider.
    if lifecycle != "sleeping" && lifecycle != "stopped" {
        protected_reasons.push("activeOrUnknownLifecycle".into());
    }
    if thread_row
        .as_ref()
        .is_some_and(|t| t.pending_message.is_some())
    {
        protected_reasons.push("pendingThreadMessage".into());
    }
    if lifecycle == "stopped" {
        protected_reasons.push("alreadyArchivedOrStopped".to_string());
    }

    // 1. Pinned / favorited / parked / tagged for follow-up / keep-awake lease.
    if session.get("isPinned").and_then(Value::as_bool) == Some(true) {
        protected_reasons.push("pinnedSession".to_string());
    }
    if session.get("isFavorite").and_then(Value::as_bool) == Some(true) {
        protected_reasons.push("favoriteSession".to_string());
    }
    if session.get("isParked").and_then(Value::as_bool) == Some(true)
        || session
            .pointer("/runtimeSettings/parkedForFollowUp")
            .and_then(Value::as_bool)
            == Some(true)
    {
        protected_reasons.push("parkedForFollowUp".to_string());
    }
    if let Some(tag) = session
        .get("sessionTag")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        protected_reasons.push("taggedSession".to_string());
        dependencies.push(format!("tag:{tag}"));
    }
    if crate::session_keep_awake::is_held_awake(project_id, session_id) {
        protected_reasons.push("keepAwakeLease".to_string());
    }

    // 2. Active working/attention state, background work, ACP channel, or foreground command.
    let activity = presentation_activity(session, now_iso);
    if lifecycle == "running" && matches!(activity.as_str(), "working" | "attention") {
        protected_reasons.push(format!("activeSession:{activity}"));
    }
    if session_background_work_detected_at(session).is_some() {
        protected_reasons.push("backgroundProcessActive".to_string());
    }
    if crate::pi_chat_channel::live(project_id, session_id).is_some()
        && lifecycle == "running"
        && activity != "idle"
    {
        protected_reasons.push("liveAcpChannelActive".to_string());
    }
    if lifecycle == "running" {
        if let Some(zmx_name) = session
            .get("sessionPersistenceName")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            if crate::zmx::zmx_session_runs_foreground_command(zmx_name) == Some(true) {
                protected_reasons.push("foregroundCommandRunning".to_string());
            }
        }
    }

    // 3. Pinned Chief, active role address owner, or active uncommitted handoff.
    if crate::chief::read_record(db).is_some_and(|c| c.key() == key) {
        protected_reasons.push("pinnedChiefSession".to_string());
    }
    if let Ok(roles) = roles_pointing_at_target(db, &key) {
        for role in roles {
            protected_reasons.push("activeRoleOwner".to_string());
            dependencies.push(role.canonical_address());
        }
    } else {
        protected_reasons.push("roleCheckFailed".into());
    }
    if let Some(hid) = session_in_active_handoff(db, &key) {
        held_reasons.push("activeUncommittedHandoff".to_string());
        dependencies.push(format!("handoff:{hid}"));
    }

    // 4. Active GBot main chat, API chat, open assignments, or active standing routine chat.
    if session
        .pointer("/runtimeSettings/gbot/main")
        .and_then(Value::as_bool)
        == Some(true)
    {
        protected_reasons.push("gbotMainChat".to_string());
    }
    if opened_by.as_deref().is_some_and(|o| o.starts_with("api:")) {
        protected_reasons.push("gbotApiChat".to_string());
    }
    let open_gbot_assignments: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM gbots_assignments WHERE chatSessionKey = ?1 AND status = 'open'",
            params![session_key_str],
            |row| row.get(0),
        )
        .unwrap_or(1);
    if open_gbot_assignments > 0 {
        protected_reasons.push("openGbotAssignment".to_string());
        dependencies.push(format!("gbotAssignments:{open_gbot_assignments}"));
    }
    // Check if this session is the CURRENT active standing chat of an enabled GBot routine.
    let active_standing_routine: Option<String> = db
        .query_row(
            "SELECT c.automationId FROM gbots_routine_checks c \
             JOIN automations a ON a.automationId = c.automationId \
             WHERE c.standingChatKey = ?1 AND c.continuity = 'standing' AND a.enabled = 1 LIMIT 1",
            params![session_key_str],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or_else(|_| Some("dependencyCheckFailed".into()));
    if let Some(auto_id) = active_standing_routine {
        protected_reasons.push("activeStandingRoutineChat".to_string());
        dependencies.push(format!("automation:{auto_id}"));
    }

    // 5. Scheduled automations & active runs.
    let active_run: Option<String> = db
        .query_row(
            "SELECT runId FROM automation_runs WHERE sessionId = ?1 AND status IN ('queued', 'running') LIMIT 1",
            params![session_id],
            |row| row.get(0),
        )
        .optional().unwrap_or_else(|_| Some("dependencyCheckFailed".into()));
    if let Some(run_id) = active_run {
        protected_reasons.push("activeAutomationRun".to_string());
        dependencies.push(format!("automationRun:{run_id}"));
    }
    let agent_session_id = session
        .pointer("/runtimeSettings/agentSessionId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let targeted_automation: Option<String> = db
        .query_row(
            "SELECT automationId FROM automations WHERE enabled = 1 AND ( \
                (json_extract(executionModeJson, '$.kind') = 'thread' \
                 AND (json_extract(executionModeJson, '$.sessionId') = ?1 \
                   OR (?2 <> '' AND json_extract(executionModeJson, '$.agentSessionId') = ?2))) \
                OR (json_extract(reportToJson, '$.kind') = 'session' \
                    AND json_extract(reportToJson, '$.projectId') = ?3 \
                    AND json_extract(reportToJson, '$.sessionId') = ?1) \
             ) LIMIT 1",
            params![session_id, agent_session_id, project_id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or_else(|_| Some("dependencyCheckFailed".into()));
    if let Some(auto_id) = targeted_automation {
        protected_reasons.push("scheduledAutomationTarget".to_string());
        dependencies.push(format!("automation:{auto_id}"));
    }

    // 6. Pending owner decisions, open questions, NeedsYou, Live pages, coming pages, approvals, secrets.
    let ny_open = crate::session_needs_you::open_count(session);
    if ny_open > 0 {
        protected_reasons.push("pendingOwnerDecision".to_string());
        dependencies.push(format!("needsYouOpen:{ny_open}"));
    }
    let q_open = crate::session_chat_open_questions::open_question_count(session);
    if q_open > 0 {
        protected_reasons.push("openQuestionOrLivePage".to_string());
        dependencies.push(format!("openQuestions:{q_open}"));
    }
    if crate::session_approval::session_awaits_approval(session, now_iso)
        || crate::session_approval::session_holds_approval_card(session, now_iso)
        || crate::session_approval::session_agent_waits_on_user(session)
        || crate::session_approval::session_awaits_answer(session)
        || crate::session_approval::session_has_question(session)
        || crate::connectors::waiting_connector_card(session).is_some()
    {
        protected_reasons.push("pendingInteractivePromptOrApproval".to_string());
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let pending_sec = state.security.approvals.list_pending(now_ms.max(0) as u64);
    if pending_sec.iter().any(|req| {
        req.requested_by.project_id.as_deref() == Some(project_id)
            && req.requested_by.session_id.as_deref() == Some(session_id)
    }) {
        protected_reasons.push("pendingSecurityApproval".to_string());
    }
    if !crate::secret_requests::list_for_session(project_id, session_id).is_empty() {
        protected_reasons.push("pendingSecretRequest".to_string());
    }
    let coming = list_open_coming_pages(db);
    let has_coming = coming.contains_key(&key)
        || coming.values().any(|pages| {
            pages.iter().any(|p| {
                p.builder_server_id.is_none()
                    && p.builder.0 == project_id
                    && p.builder.1 == session_id
            })
        });
    if has_coming {
        protected_reasons.push("openComingLivePage".to_string());
    }

    // 7. Coordinator open items / active child threads / unreported worker thread.
    if let Some(ref th) = thread_row {
        if !th.is_resolved() {
            if th.reported_at.is_none() {
                protected_reasons.push("unreportedThread".to_string());
            } else {
                held_reasons.push("unresolvedThread".to_string());
            }
            dependencies.push(format!(
                "coordinator:{}:{}",
                th.coordinator_project_id, th.coordinator_session_id
            ));
        }
        // Check if an open coordinator work item is still attached to this thread.
        if let Ok(items) = list_work_items(db, &th.coordinator_key()) {
            for item in items {
                if item.dropped_at.is_none()
                    && item.finished_at.is_none()
                    && item.status != "finished"
                    && item.has_thread(project_id, session_id)
                {
                    protected_reasons.push("attachedToOpenWorkItem".to_string());
                    dependencies.push(item.reference());
                    break;
                }
            }
        }
    }
    if !retired {
        if let Ok(own_items) = list_work_items(db, &key) {
            let open_cnt = own_items
                .iter()
                .filter(|it| {
                    it.dropped_at.is_none() && it.finished_at.is_none() && it.status != "finished"
                })
                .count();
            if open_cnt > 0 {
                protected_reasons.push("openCoordinatorWorkItems".to_string());
                dependencies.push(format!("openWorkItems:{open_cnt}"));
            }
        }
        if let Ok(child_threads) = list_threads_for(db, project_id, session_id) {
            let active_children = child_threads
                .iter()
                .filter(|t| !t.is_resolved())
                .filter(|t| {
                    repository
                        .get_session(&t.project_id, &t.session_id)
                        .ok()
                        .flatten()
                        .is_some_and(|s| {
                            matches!(
                                effective_lifecycle_state(&s).as_str(),
                                "running" | "sleeping"
                            )
                        })
                })
                .count();
            if active_children > 0 {
                protected_reasons.push("activeChildThreads".to_string());
                dependencies.push(format!("childThreads:{active_children}"));
            }
        }
    }

    // 8. Armed delayed sends (either direction), queued prompts, pending reminders, held notes.
    let delayed_cnt: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM delayed_sends \
             WHERE state IN ('armed', 'firing') \
               AND ((projectId = ?1 AND sessionId = ?2) \
                 OR (watchedProjectId = ?1 AND watchedSessionId = ?2))",
            params![project_id, session_id],
            |row| row.get(0),
        )
        .unwrap_or(1);
    if delayed_cnt > 0 {
        protected_reasons.push("armedDelayedSend".to_string());
    }
    if crate::session_chat_queue::session_has_pending_session_chat_queue(db, project_id, session_id)
    {
        protected_reasons.push("queuedChatPrompts".to_string());
    }
    let pending_rem: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM agent_reminders WHERE projectId = ?1 AND sessionId = ?2 AND status = 'pending'",
            params![project_id, session_id],
            |row| row.get(0),
        )
        .unwrap_or(1);
    if pending_rem > 0 {
        protected_reasons.push("pendingReminder".to_string());
    }
    let held_key = format!("heldWithNext:{project_id}:{session_id}");
    let has_held: bool = db
        .query_row(
            "SELECT value FROM metadata WHERE key = ?1",
            params![held_key],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
        .is_some_and(|v| !v.is_empty());
    if has_held {
        held_reasons.push("heldWithNextMessage".to_string());
    }

    // Deduplicate reasons while preserving order.
    let mut seen = HashSet::new();
    protected_reasons.retain(|r| seen.insert(r.clone()));
    held_reasons.retain(|r| seen.insert(r.clone()));

    let (eligible, status, reasons) = if !protected_reasons.is_empty() {
        protected_reasons.extend(held_reasons);
        (false, "protected".to_string(), protected_reasons)
    } else if !held_reasons.is_empty() {
        (false, "held".to_string(), held_reasons)
    } else {
        let ok_reason = match category.as_str() {
            "gbot_routine_chats" => "eligibleCompletedRoutineChat",
            "retired_backups" => "eligibleRetiredHandoffBackup",
            "finished_team_chats" => "eligibleFinishedTeamChat",
            _ => "eligibleIdleSession",
        };
        (true, "eligible".to_string(), vec![ok_reason.to_string()])
    };

    SessionProtectionReport {
        eligible,
        status,
        category,
        bot_id,
        opened_by,
        reasons,
        dependencies,
    }
}

/// Checks cloud sync root / cloud placeholders (`SF_DATALESS`, Windows `OFFLINE`/`RECALL_*`,
/// `.icloud` stubs) AND live processes holding a path open. Strictly fail-closed on timeout.
pub fn inspect_path_cloud_and_process_guards(path: &Path) -> (Vec<String>, Vec<String>) {
    let mut reasons = Vec::new();
    let mut deps = Vec::new();
    if path.ancestors().any(|p| p.is_symlink()) {
        return (vec!["symbolicLink".into()], deps);
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    if let Some(ref home_dir) = home {
        if let Some(root) = sync_root_of(path, home_dir) {
            reasons.push("cloudSyncRoot".to_string());
            deps.push(format!("cloudRoot:{}", root.display()));
        }
    }
    // Cross-platform cloud-sync path / stub recognition so cloud placeholders are NEVER called
    // "broken" on any OS.
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if lower.contains("/library/mobile documents")
        || lower.contains("/library/cloudstorage/")
        || lower.contains("/onedrive")
        || lower.contains("/dropbox/")
        || lower.contains("/google drive")
    {
        if !reasons.iter().any(|r| r == "cloudSyncRoot") {
            reasons.push("cloudSyncRoot".to_string());
        }
    }
    if path.exists() {
        match first_placeholder(path, Duration::from_secs(2)) {
            Ok(Some(stub)) => {
                reasons.push("cloudPlaceholder".to_string());
                deps.push(format!("placeholder:{}", stub.display()));
            }
            Err(()) => {
                reasons.push("cloudPlaceholderCheckTimedOut".to_string());
            }
            Ok(None) => {}
        }
        if has_icloud_stub_file(path, 256) {
            if !reasons.iter().any(|r| r == "cloudPlaceholder") {
                reasons.push("cloudPlaceholder".to_string());
            }
        }
        let target_norm = path
            .canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_string();
        let target_prefix = format!("{target_norm}{}", std::path::MAIN_SEPARATOR);
        match processes_using(
            &|candidate| candidate == target_norm || candidate.starts_with(&target_prefix),
            Duration::from_secs(2),
        ) {
            Ok(open) => {
                if !open.cwd.is_empty() || !open.files.is_empty() {
                    reasons.push("activeProcessUsingPath".to_string());
                    for proc_name in open.cwd.into_iter().chain(open.files.into_iter()).take(5) {
                        deps.push(format!("process:{proc_name}"));
                    }
                }
            }
            Err(()) => {
                reasons.push("processScanTimedOut".to_string());
            }
        }
    }
    (reasons, deps)
}

fn has_icloud_stub_file(root: &Path, max_entries: usize) -> bool {
    let mut visited = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > max_entries {
                return false;
            }
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str.ends_with(".icloud")
                || name_str.ends_with(".gdoc")
                || name_str.ends_with(".gsheet")
            {
                return true;
            }
            if entry
                .file_type()
                .ok()
                .is_some_and(|ft| ft.is_dir() && !ft.is_symlink())
            {
                stack.push(entry.path());
            }
        }
    }
    false
}

fn run_git_readonly(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(["--no-optional-locks", "-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

// Compare the complete before/after blob IDs and modes. Whitespace-insensitive
// patch IDs alone cannot prove that a squash preserved the exact changes.
fn raw_changes(cwd: &Path, from: &str, to: &str) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .args([
            "--no-optional-locks",
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
            from,
            to,
            "--",
        ])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

/// Runs fresh, strictly read-only git checks against `worktree_path`: dirty/untracked files,
/// non-rebuildable hidden/ignored assets, stashes, populated submodules, locked state, and exact
/// branch-tip merge evidence (ancestry or a matching squash).
pub fn inspect_git_worktree_merge_evidence(
    worktree_path: &Path,
    repo_root: Option<&Path>,
    explicit_base_ref: Option<&str>,
) -> MergeEvidence {
    let mut reasons = Vec::new();
    let path_str = worktree_path.to_string_lossy().to_string();

    let tip_oid = run_git_readonly(worktree_path, &["rev-parse", "--verify", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let branch = run_git_readonly(worktree_path, &["symbolic-ref", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let status_out = run_git_readonly(
        worktree_path,
        &["status", "--porcelain=v1", "--untracked-files=all"],
    );
    let dirty_or_untracked = match status_out {
        Some(ref out) => !out.trim().is_empty(),
        None => true, // fail closed
    };
    if dirty_or_untracked {
        reasons.push("uncommittedOrUntrackedWork".to_string());
    }

    let hidden_assets = match worktree_hidden_work(&path_str) {
        Some(Some(hidden)) => {
            reasons.push("ignoredOrHiddenAssets".to_string());
            match hidden {
                crate::worktree_sessions::WorktreeHiddenWork::Ignored(files)
                | crate::worktree_sessions::WorktreeHiddenWork::Hidden(files) => {
                    files.into_iter().take(10).collect()
                }
            }
        }
        Some(None) => Vec::new(),
        None => {
            reasons.push("hiddenWorkCheckFailed".to_string());
            Vec::new()
        }
    };

    let has_stashes = run_git_readonly(worktree_path, &["stash", "list"])
        .map(|s| !s.trim().is_empty())
        .unwrap_or(true);
    if has_stashes {
        reasons.push("gitStashPresent".to_string());
    }

    let has_populated_submodules = worktree_has_populated_submodules(&path_str);
    if has_populated_submodules {
        reasons.push("populatedSubmodules".to_string());
    }

    let is_locked = repo_root
        .map(|r| worktree_is_locked(&r.to_string_lossy(), &path_str))
        .unwrap_or(false);
    if is_locked {
        reasons.push("worktreeLocked".to_string());
    }

    // Resolve default base ref (`origin/HEAD`, `refs/remotes/origin/main`, `main`, `master`).
    let base_ref = explicit_base_ref.map(str::to_string).or_else(|| {
        for candidate in [
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
            "refs/remotes/origin/master",
            "main",
            "master",
        ] {
            if run_git_readonly(worktree_path, &["rev-parse", "--verify", candidate]).is_some() {
                return Some(candidate.to_string());
            }
        }
        None
    });

    let mut merged = false;
    let mut method = "unmerged".to_string();
    let mut matched_commit: Option<String> = None;

    if let (Some(ref tip), Some(ref base)) = (&tip_oid, &base_ref) {
        // 1. Direct ancestry: fast path for merge/fast-forward commits.
        if run_git_readonly(worktree_path, &["merge-base", "--is-ancestor", tip, base]).is_some() {
            merged = true;
            method = "ancestry".to_string();
            matched_commit = Some(tip.clone());
        } else if let Some(mb) = run_git_readonly(worktree_path, &["merge-base", base, tip]) {
            let mb = mb.trim();
            if let Some(delta) = raw_changes(worktree_path, mb, tip) {
                if let Some(history) = run_git_readonly(
                    worktree_path,
                    &[
                        "log",
                        "--first-parent",
                        "--max-count=100",
                        "--format=%H",
                        &format!("{mb}..{base}"),
                    ],
                ) {
                    for commit in history.lines().filter(|s| !s.is_empty()) {
                        if raw_changes(worktree_path, &format!("{commit}^"), commit).as_ref()
                            == Some(&delta)
                        {
                            merged = true;
                            method = "squashExactChanges".into();
                            matched_commit = Some(commit.to_string());
                            break;
                        }
                    }
                }
            }
        }
        if run_git_readonly(worktree_path, &["rev-parse", "--verify", "HEAD"])
            .as_deref()
            .map(str::trim)
            != Some(tip.as_str())
        {
            merged = false;
            reasons.push("tipChangedDuringPreview".into());
        }
    } else {
        method = "missingTipOrBaseRef".to_string();
    }

    if !merged {
        reasons.push("unmergedWork".to_string());
    }

    MergeEvidence {
        branch,
        tip_oid,
        base_ref,
        merged,
        method,
        matched_commit,
        dirty_or_untracked,
        hidden_assets,
        has_stashes,
        has_populated_submodules,
        is_locked,
        reasons,
    }
}

/// Checks if any non-retired Live page stored on disk references `candidate_path` as its `sourcePath`.
pub fn live_page_dependencies_in_path(root_dir: &Path, candidate_path: &Path) -> Vec<String> {
    let visual_dir = root_dir.join("visual-pages");
    let Ok(entries) = std::fs::read_dir(&visual_dir) else {
        return Vec::new();
    };
    let norm = candidate_path
        .canonicalize()
        .unwrap_or_else(|_| candidate_path.to_path_buf())
        .to_string_lossy()
        .to_string();
    let prefix = format!("{norm}{}", std::path::MAIN_SEPARATOR);
    let mut matches = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&p) else {
            continue;
        };
        let Ok(meta) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if meta.get("retiredAt").and_then(Value::as_str).is_some() {
            continue;
        }
        let Some(src) = meta.get("sourcePath").and_then(Value::as_str) else {
            continue;
        };
        if src == norm || src.starts_with(&prefix) {
            let id = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("page")
                .to_string();
            matches.push(format!("livePage:{id}"));
            if matches.len() >= 10 {
                break;
            }
        }
    }
    matches
}
