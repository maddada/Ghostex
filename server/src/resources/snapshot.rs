//! Canonical Resources snapshot builder: groups processes with zero double-counting into
//! `/tmp RAM disk`, `BUILDS`, `APPS` (`Ghostex` + `Other apps`), and `AGENTS`, sorted heaviest-first.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::memory_guard::PressureLevel;
use crate::server::AppState;
use crate::storage::open_gxserver_database;

use super::connectors::{is_ghostex_tool_server, Chat, Connectors};
use super::model::{
    bytes_to_mb, format_mb_compact, AuditProcess, MachineResourcesSummary, ProcessMember,
    ResourceChild, ResourceRow, ResourceRowKind, ResourcesSnapshot, SampledProcess, SystemMemory,
    TmpfsInfo,
};

/// Show Linux `/tmp RAM disk` row when tmpfs holds at least this much, or has >= 200 MB safe to clean.
const TMPFS_SHOW_MIN_MB: f64 = 500.0;
const TMPFS_SAFE_SHOW_MIN_MB: f64 = 200.0;
/// Pull a heavy non-MCP child command subtree out of an agent row into `BUILDS` at this threshold.
const EXTRACT_ATTACHED_BUILD_BYTES: u64 = 200 * 1024 * 1024;
/// Pull a detached `ZMX_SESSION` command subtree into `BUILDS` at this threshold.
const EXTRACT_DETACHED_BUILD_BYTES: u64 = 80 * 1024 * 1024;
/// An agent process itself using at least this much resident RAM gets the Restart agent button.
const BLOATED_AGENT_BYTES: u64 = 1024 * 1024 * 1024;

struct SessionMeta {
    project_id: String,
    session_id: String,
    project_title: String,
    title: String,
    zmx_name: String,
    agent_id: Option<String>,
    native_chat: bool,
    idle_candidate: bool,
}

pub(crate) fn build_snapshot(
    state: &AppState,
    processes: &[SampledProcess],
    system: &SystemMemory,
    tmpfs: Option<&TmpfsInfo>,
    pressure: Option<PressureLevel>,
    memory_metric: &str,
) -> ResourcesSnapshot {
    let mut children_by_parent: HashMap<u32, Vec<&SampledProcess>> = HashMap::new();
    for proc in processes {
        children_by_parent.entry(proc.ppid).or_default().push(proc);
    }

    let mut ghostex_pids: HashSet<u32> = processes
        .iter()
        .filter(|proc| is_ghostex_core_process(proc))
        .map(|proc| proc.pid)
        .collect();
    // The Codex or Antigravity all Native chats share is no single chat's: it is part of Ghostex,
    // and only the commands it runs are a chat's (they carry its session).
    let shared_agents: HashMap<u32, &'static str> = {
        let table: Vec<_> = processes
            .iter()
            .map(|proc| (proc.pid, proc.ppid, proc.command.as_str()))
            .collect();
        let commands = processes
            .iter()
            .filter(|proc| proc.session_tag.is_some())
            .map(|proc| proc.pid)
            .collect();
        crate::acp::shared_codex_processes::shared_programs(&table, &commands)
    };
    ghostex_pids.extend(shared_agents.keys());

    let sessions = load_session_metadata(state);
    let zmx_names: Vec<String> = sessions.iter().map(|s| s.zmx_name.clone()).collect();
    let zmx_agent_pids: HashMap<String, u32> = if zmx_names.is_empty() {
        HashMap::new()
    } else {
        crate::zmx::read_display_zmx_session_process_identities(&zmx_names, &state.paths.home_dir)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(name, identity)| {
                let pid = u32::try_from(identity.process_id?).ok()?;
                Some((name, pid))
            })
            .collect()
    };

    let mut claimed: HashSet<u32> = HashSet::new();
    let mut rows: Vec<ResourceRow> = Vec::new();
    let mut connectors = Connectors::default();

    // 1. Linux RAM /tmp row (when /tmp is tmpfs and big enough to matter).
    let (tmpfs_mb, tmpfs_safe_mb) = match tmpfs {
        Some(info) => (bytes_to_mb(info.used_bytes), bytes_to_mb(info.safe_bytes)),
        None => (0.0, 0.0),
    };
    if let Some(info) = tmpfs {
        if tmpfs_mb >= TMPFS_SHOW_MIN_MB || tmpfs_safe_mb >= TMPFS_SAFE_SHOW_MIN_MB {
            rows.push(build_tmpfs_row(info));
        }
    }

    // 2. Active Ghostex sessions (both attached zmx trees and detached `ZMX_SESSION` trees).
    for meta in &sessions {
        let mut daemon_roots: Vec<&SampledProcess> = processes
            .iter()
            .filter(|proc| {
                !claimed.contains(&proc.pid)
                    && !ghostex_pids.contains(&proc.pid)
                    && zmx_session_name(&proc.command) == Some(meta.zmx_name.as_str())
            })
            .collect();

        // On Windows (where the sampler only has image paths, not command-line argv), fall back
        // to the session's provider/wmx root PID so running Windows agents still get AGENTS rows.
        if daemon_roots.is_empty() {
            if let Some(&hint_pid) = zmx_agent_pids.get(&meta.zmx_name) {
                if !claimed.contains(&hint_pid) && !ghostex_pids.contains(&hint_pid) {
                    if let Some(root) = processes.iter().find(|p| p.pid == hint_pid) {
                        daemon_roots.push(root);
                    }
                }
            }
        }

        // Walk attached tree under zmx daemons/clients, stopping at Ghostex core processes.
        let mut attached_tree: Vec<&SampledProcess> = Vec::new();
        let mut local_seen: HashSet<u32> = HashSet::new();
        for root in daemon_roots.drain(..) {
            descend_unclaimed(
                &children_by_parent,
                root,
                &claimed,
                &ghostex_pids,
                &mut local_seen,
                &mut attached_tree,
            );
        }

        // Detached processes adopted by init/launchd carrying `ZMX_SESSION=<zmx_name>`.
        let mut detached_groups: Vec<Vec<&SampledProcess>> = Vec::new();
        for proc in processes {
            if claimed.contains(&proc.pid)
                || local_seen.contains(&proc.pid)
                || ghostex_pids.contains(&proc.pid)
            {
                continue;
            }
            if proc.session_tag.as_deref() == Some(meta.zmx_name.as_str()) {
                let mut group = Vec::new();
                descend_unclaimed(
                    &children_by_parent,
                    proc,
                    &claimed,
                    &ghostex_pids,
                    &mut local_seen,
                    &mut group,
                );
                if !group.is_empty() {
                    detached_groups.push(group);
                }
            }
        }

        if attached_tree.is_empty() && detached_groups.is_empty() {
            continue;
        }
        for &pid in &local_seen {
            claimed.insert(pid);
        }

        let agent_pid = resolve_agent_pid(
            &attached_tree,
            &children_by_parent,
            &meta.zmx_name,
            zmx_agent_pids.get(&meta.zmx_name).copied(),
        );

        let mut extracted_pids: HashSet<u32> = HashSet::new();
        let mut has_active_build = false;

        // 2a. Detached subtrees that look like builds/commands or exceed threshold -> BUILDS rows
        // (keep detached MCP tool servers attached to their owning agent, never as stoppable Builds).
        for (idx, group) in detached_groups.iter().enumerate() {
            if subtree_is_mcp(group) {
                continue;
            }
            let total_bytes: u64 = group.iter().map(|p| p.memory_bytes).sum();
            if total_bytes >= EXTRACT_DETACHED_BUILD_BYTES || group_is_build_like(group) {
                for p in group {
                    extracted_pids.insert(p.pid);
                }
                has_active_build = true;
                rows.push(build_command_row(
                    format!(
                        "build-detached-{}-{}-{idx}",
                        meta.project_id, meta.session_id
                    ),
                    meta,
                    group,
                    true,
                ));
            }
        }

        // 2b. Heavy child subtrees directly under the agent (or its shell) -> BUILDS rows.
        if let Some(a_pid) = agent_pid {
            for child in children_by_parent.get(&a_pid).into_iter().flatten() {
                if extracted_pids.contains(&child.pid)
                    || ghostex_pids.contains(&child.pid)
                    || !local_seen.contains(&child.pid)
                {
                    continue;
                }
                let mut subtree = Vec::new();
                let mut sub_seen = HashSet::new();
                descend_restricted(
                    &children_by_parent,
                    child,
                    &local_seen,
                    &extracted_pids,
                    &mut sub_seen,
                    &mut subtree,
                );
                let sub_bytes: u64 = subtree.iter().map(|p| p.memory_bytes).sum();
                if should_extract_as_build(&subtree, sub_bytes) {
                    for p in &subtree {
                        extracted_pids.insert(p.pid);
                    }
                    has_active_build = true;
                    rows.push(build_command_row(
                        format!(
                            "build-{}-{}-{}",
                            meta.project_id, meta.session_id, child.pid
                        ),
                        meta,
                        &subtree,
                        false,
                    ));
                }
            }
        }

        // 2c. Remaining processes stay on the AGENTS row.
        let mut remaining: Vec<&SampledProcess> = attached_tree
            .into_iter()
            .chain(detached_groups.into_iter().flatten())
            .filter(|p| !extracted_pids.contains(&p.pid))
            .collect();
        if remaining.is_empty() {
            continue;
        }
        remaining.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
        let in_connectors = connectors.gather(
            Chat {
                project_id: &meta.project_id,
                session_id: &meta.session_id,
                title: &meta.title,
            },
            &remaining,
            agent_pid,
        );
        rows.push(build_agent_row(
            meta,
            &remaining,
            agent_pid,
            has_active_build,
            &in_connectors,
        ));
    }

    // 3. Unclaimed Ghostex core processes -> single "Ghostex" APPS row (fixes Linux RAM 0 MB!).
    let ghostex_procs: Vec<&SampledProcess> = processes
        .iter()
        .filter(|proc| !claimed.contains(&proc.pid) && ghostex_pids.contains(&proc.pid))
        .collect();
    if !ghostex_procs.is_empty() {
        for proc in &ghostex_procs {
            claimed.insert(proc.pid);
        }
        rows.push(build_ghostex_app_row(&ghostex_procs, &shared_agents));
    }

    // 4. Remaining user processes -> read-only "Other apps" row (Hyprland, Chrome, quickshell, etc.).
    let other_procs: Vec<&SampledProcess> = processes
        .iter()
        .filter(|proc| !claimed.contains(&proc.pid))
        .collect();
    if !other_procs.is_empty() {
        if let Some(other_row) = build_other_apps_row(&other_procs) {
            rows.push(other_row);
        }
    }

    // Sort rows heaviest-first within each kind; UI can also re-group by project.
    rows.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.title.cmp(&b.title))
    });

    let apps_and_agents_mb: f64 = rows
        .iter()
        .filter(|r| r.kind != ResourceRowKind::Tmp)
        .map(|r| r.memory_mb)
        .sum();
    let total_cpu: f64 = rows
        .iter()
        .filter(|r| r.kind != ResourceRowKind::Tmp)
        .filter_map(|r| r.cpu)
        .sum();
    let (idle_sleep_count, idle_sleep_mb) = rows
        .iter()
        .filter(|r| r.kind == ResourceRowKind::Agent && r.idle)
        .fold((0usize, 0.0_f64), |(count, mb), r| {
            (count + 1, mb + r.memory_mb)
        });

    let pressure_level = pressure.unwrap_or(PressureLevel::Normal);
    let machine = MachineResourcesSummary {
        computer_name: crate::connected_computers::this_computer_name(),
        total_ram_mb: bytes_to_mb(system.total_bytes),
        used_ram_mb: bytes_to_mb(system.used_bytes),
        available_ram_mb: bytes_to_mb(system.available_bytes),
        apps_and_agents_mb,
        swap_used_mb: bytes_to_mb(system.swap_used_bytes),
        swap_total_mb: bytes_to_mb(system.swap_total_bytes),
        tmpfs_is_ram: system.tmpfs_is_ram,
        tmpfs_mb,
        tmpfs_safe_mb,
        pressure: pressure_level.as_str().to_string(),
        memory_tight: pressure_level >= PressureLevel::Warning,
        total_cpu,
        idle_sleep_count,
        idle_sleep_mb,
        memory_metric: memory_metric.to_string(),
        sampled_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };

    let mut audit_processes: Vec<AuditProcess> = processes
        .iter()
        .map(|p| AuditProcess {
            pid: p.pid,
            ppid: p.ppid,
            cpu: p.cpu,
            memory_mb: bytes_to_mb(p.memory_bytes),
            swap_mb: bytes_to_mb(p.swap_bytes),
            name: p.exe_name.clone(),
        })
        .collect();
    audit_processes.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.pid.cmp(&b.pid))
    });

    ResourcesSnapshot {
        machine,
        rows,
        connectors: connectors.into_rows(),
        processes: audit_processes,
    }
}

fn load_session_metadata(state: &AppState) -> Vec<SessionMeta> {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return Vec::new();
    };
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_titles: HashMap<String, String> = repo
        .list_projects_without_session_history()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|proj| {
            let id = proj.get("projectId").and_then(Value::as_str)?.to_string();
            let name = proj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Project")
                .to_string();
            Some((id, name))
        })
        .collect();
    let sessions = repo.running_sessions().unwrap_or_default();
    sessions
        .iter()
        .filter_map(|session| {
            if crate::agentbox::is_agentbox_session(session) {
                return None;
            }
            let project_id = session
                .get("projectId")
                .and_then(Value::as_str)?
                .to_string();
            let session_id = session
                .get("sessionId")
                .and_then(Value::as_str)?
                .to_string();
            let zmx_name = crate::zmx::provider_zmx_session_name(session).ok()?;
            let project_title = project_titles
                .get(&project_id)
                .cloned()
                .unwrap_or_else(|| "No project".to_string());
            let title = non_empty(session, "primaryTitle")
                .or_else(|| non_empty(session, "title"))
                .or_else(|| non_empty(session, "terminalTitle"))
                .unwrap_or_else(|| "Agent".to_string());
            let agent_id = crate::session_chat_follower::session_chat_agent_for_session(session)
                .or_else(|| non_empty(session, "agentId"))
                .map(|id| normalize_agent_id(&id));
            let native_chat = crate::session_native_release::is_native_chat(session);
            let lifecycle = crate::presentation::effective_lifecycle_state(session);
            let activity = session
                .get("activity")
                .and_then(Value::as_str)
                .unwrap_or("");
            let awaiting_approval =
                session.get("awaitingApproval").and_then(Value::as_bool) == Some(true);
            let pending_q = session
                .get("pendingQuestionCount")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let awaiting_ans = session.get("awaitingAnswer").and_then(Value::as_bool) == Some(true);
            let has_bg = non_empty(session, "backgroundWorkDetectedAt").is_some();
            let idle_candidate = lifecycle == "running"
                && activity == "idle"
                && !awaiting_approval
                && !ghostex_gx_protocol::session_has_question(pending_q, awaiting_ans)
                && !has_bg;
            Some(SessionMeta {
                project_id,
                session_id,
                project_title,
                title,
                zmx_name,
                agent_id,
                native_chat,
                idle_candidate,
            })
        })
        .collect()
}

fn non_empty(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn normalize_agent_id(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("claude") {
        "claude".to_string()
    } else if lower.contains("codex") {
        "codex".to_string()
    } else if lower.contains("antigravity") || lower == "agy" {
        "antigravity".to_string()
    } else if lower.contains("opencode") {
        "opencode".to_string()
    } else if lower.contains("cursor") {
        "cursor".to_string()
    } else if lower.contains("gemini") {
        "gemini".to_string()
    } else if lower.contains("copilot") {
        "copilot".to_string()
    } else if lower.contains("grok") {
        "grok".to_string()
    } else if lower.contains("hermes") {
        "hermes".to_string()
    } else if lower == "pi" || lower.starts_with("pi-") {
        "pi".to_string()
    } else {
        lower
    }
}

fn agent_display_name(agent_id: Option<&str>) -> &'static str {
    match agent_id {
        Some("claude") => "Claude",
        Some("codex") => "Codex",
        Some("antigravity") => "Antigravity",
        Some("opencode") => "OpenCode",
        Some("neon-hub") => "Neon Hub",
        Some("cursor") => "Cursor",
        Some("gemini") => "Gemini",
        Some("copilot") => "Copilot",
        Some("grok") => "Grok",
        Some("hermes") => "Hermes",
        Some("pi") => "Pi",
        _ => "Agent",
    }
}

fn build_tmpfs_row(info: &TmpfsInfo) -> ResourceRow {
    let total_mb = bytes_to_mb(info.used_bytes);
    let safe_mb = bytes_to_mb(info.safe_bytes);
    let safe_names: Vec<String> = info
        .buckets
        .iter()
        .filter(|b| b.safe)
        .map(|b| b.label.to_lowercase())
        .collect();
    let subtitle = if safe_mb >= 1.0 {
        format!("{} safe to clean", format_mb_compact(safe_mb))
    } else {
        "All in use".to_string()
    };
    let clean_tooltip = if safe_mb >= 1.0 {
        let joined = join_plain_list(&safe_names);
        Some(format!(
            "Removes {joined}: {}. Files in use stay.",
            format_mb_compact(safe_mb)
        ))
    } else {
        None
    };
    let children = info
        .buckets
        .iter()
        .map(|b| ResourceChild {
            label: b.label.clone(),
            subtitle: Some(if b.safe { "safe" } else { "in use" }.to_string()),
            pid: None,
            cpu: None,
            memory_mb: bytes_to_mb(b.bytes),
            swap_mb: None,
            safe_to_clean: Some(b.safe),
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        })
        .collect();
    ResourceRow {
        id: "tmpfs".to_string(),
        kind: ResourceRowKind::Tmp,
        title: "/tmp RAM disk".to_string(),
        subtitle,
        icon: "folder".to_string(),
        agent_id: None,
        project_id: None,
        project_title: None,
        session_id: None,
        owner_project_id: None,
        owner_session_id: None,
        owner_title: None,
        cpu: None,
        memory_mb: total_mb,
        swap_mb: 0.0,
        connectors_mb: 0.0,
        pids: Vec::new(),
        members: Vec::new(),
        children,
        idle: false,
        native_chat: false,
        has_active_build: false,
        bloated: false,
        can_focus: false,
        can_stop_build: false,
        can_restart_agent: false,
        can_sleep: false,
        can_close: false,
        can_clean_tmp: safe_mb >= 1.0,
        can_open_tmp: true,
        stop_tooltip: None,
        restart_tooltip: None,
        clean_tooltip,
    }
}

fn build_command_row(
    id: String,
    meta: &SessionMeta,
    group: &[&SampledProcess],
    detached: bool,
) -> ResourceRow {
    let mut sorted: Vec<&SampledProcess> = group.to_vec();
    sorted.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));
    let total_bytes: u64 = sorted.iter().map(|p| p.memory_bytes).sum();
    let total_mb = bytes_to_mb(total_bytes);
    let swap_mb = bytes_to_mb(sorted.iter().map(|p| p.swap_bytes).sum());
    let total_cpu: f64 = sorted.iter().map(|p| p.cpu).sum();

    let title = plain_build_title(&sorted, detached);
    let short_owner = shorten_words(&meta.title, 22);
    let tag = if detached {
        "detached".to_string()
    } else {
        primary_tool_word(&sorted)
    };
    let subtitle = format!("{short_owner} · {tag}");
    let stop_tooltip = build_stop_tooltip(&sorted, detached, total_mb);

    let children = build_sorted_process_children(&sorted, &HashSet::new());
    let members = sorted
        .iter()
        .map(|p| ProcessMember {
            pid: p.pid,
            start: p.start,
        })
        .collect();
    let pids = sorted.iter().map(|p| p.pid).collect();
    let combined_session = format!("combined-session:{}:{}", meta.project_id, meta.session_id);

    ResourceRow {
        id,
        kind: ResourceRowKind::Build,
        title,
        subtitle,
        icon: "cpu".to_string(),
        agent_id: None,
        project_id: Some(meta.project_id.clone()),
        project_title: Some(meta.project_title.clone()),
        session_id: Some(combined_session.clone()),
        owner_project_id: Some(meta.project_id.clone()),
        owner_session_id: Some(meta.session_id.clone()),
        owner_title: Some(meta.title.clone()),
        cpu: Some(total_cpu),
        memory_mb: total_mb,
        swap_mb,
        connectors_mb: 0.0,
        pids,
        members,
        children,
        idle: false,
        native_chat: meta.native_chat,
        has_active_build: false,
        bloated: false,
        can_focus: true,
        can_stop_build: !cfg!(target_os = "windows"),
        can_restart_agent: false,
        can_sleep: false,
        can_close: false,
        can_clean_tmp: false,
        can_open_tmp: false,
        stop_tooltip: Some(stop_tooltip),
        restart_tooltip: None,
        clean_tooltip: None,
    }
}

fn build_agent_row(
    meta: &SessionMeta,
    procs: &[&SampledProcess],
    agent_pid: Option<u32>,
    has_active_build: bool,
    in_connectors: &HashSet<u32>,
) -> ResourceRow {
    let total_bytes: u64 = procs.iter().map(|p| p.memory_bytes).sum();
    let total_mb = bytes_to_mb(total_bytes);
    let swap_mb = bytes_to_mb(procs.iter().map(|p| p.swap_bytes).sum());
    let connectors_mb = bytes_to_mb(
        procs
            .iter()
            .filter(|p| in_connectors.contains(&p.pid))
            .map(|p| p.memory_bytes)
            .sum(),
    );
    let total_cpu: f64 = procs.iter().map(|p| p.cpu).sum();

    let agent_self_bytes = agent_pid
        .and_then(|pid| procs.iter().find(|p| p.pid == pid))
        .map(|p| p.memory_bytes)
        .unwrap_or(0);
    let bloated = agent_self_bytes >= BLOATED_AGENT_BYTES;
    let agent_name = agent_display_name(meta.agent_id.as_deref());
    let idle = meta.idle_candidate && !has_active_build;

    let subtitle = if idle {
        format!("{agent_name} · idle")
    } else if procs.len() == 1 {
        format!("{agent_name} · 1 process")
    } else {
        format!("{agent_name} · {} processes", procs.len())
    };

    let restart_tooltip = bloated.then(|| {
        let self_mb = bytes_to_mb(agent_self_bytes);
        let est_free = (self_mb - 180.0).max(100.0);
        format!(
            "{agent_name} grew to {}. Restarts it on the same chat, freeing about {}.",
            format_mb_compact(self_mb),
            format_mb_compact(est_free),
        )
    });

    let children = build_sorted_process_children(procs, in_connectors);
    let members = procs
        .iter()
        .map(|p| ProcessMember {
            pid: p.pid,
            start: p.start,
        })
        .collect();
    let pids = procs.iter().map(|p| p.pid).collect();
    let combined_session = format!("combined-session:{}:{}", meta.project_id, meta.session_id);

    ResourceRow {
        id: format!("agent-{}-{}", meta.project_id, meta.session_id),
        kind: ResourceRowKind::Agent,
        title: meta.title.clone(),
        subtitle,
        icon: "terminal".to_string(),
        agent_id: meta.agent_id.clone(),
        project_id: Some(meta.project_id.clone()),
        project_title: Some(meta.project_title.clone()),
        session_id: Some(combined_session),
        owner_project_id: Some(meta.project_id.clone()),
        owner_session_id: Some(meta.session_id.clone()),
        owner_title: Some(meta.title.clone()),
        cpu: Some(total_cpu),
        memory_mb: total_mb,
        swap_mb,
        connectors_mb,
        pids,
        members,
        children,
        idle,
        native_chat: meta.native_chat,
        has_active_build,
        bloated,
        can_focus: true,
        can_stop_build: false,
        can_restart_agent: bloated,
        // CDXC:SessionSleep 2026-12-17 DECISION:
        // User (W582, Q1780): show Sleep on both terminal and native-chat rows inside Resources so
        // heavy idle native chats can be freed on demand without waiting for automatic release.
        // Sidebar context menus keep the 2026-11-27 rule.
        can_sleep: true,
        // CDXC:Resources 2026-09-08 DECISION: keep Close session to the right of Sleep.
        can_close: true,
        can_clean_tmp: false,
        can_open_tmp: false,
        stop_tooltip: None,
        restart_tooltip,
        clean_tooltip: None,
    }
}

fn build_ghostex_app_row(
    procs: &[&SampledProcess],
    shared_agents: &HashMap<u32, &'static str>,
) -> ResourceRow {
    let total_mb = bytes_to_mb(procs.iter().map(|p| p.memory_bytes).sum());
    let swap_mb = bytes_to_mb(procs.iter().map(|p| p.swap_bytes).sum());
    let total_cpu: f64 = procs.iter().map(|p| p.cpu).sum();

    let mut helpers: Vec<&SampledProcess> = Vec::new();
    let mut singles: Vec<(&str, &SampledProcess)> = Vec::new();
    let mut other: Vec<&SampledProcess> = Vec::new();
    let mut shared: BTreeMap<&str, Vec<&SampledProcess>> = BTreeMap::new();

    for &proc in procs {
        let lower = proc.command.to_ascii_lowercase();
        let exe = proc.exe_name.to_ascii_lowercase();
        if let Some(agent) = shared_agents.get(&proc.pid) {
            shared.entry(agent).or_default().push(proc);
        } else if is_cef_helper(proc) {
            helpers.push(proc);
        } else if exe == "gxserver" || exe == "gxserver.exe" {
            singles.push(("gxserver", proc));
        } else if matches!(
            exe.as_str(),
            "ghostex" | "ghostex-gpui" | "ghostex.exe" | "ghostex-gpui.exe"
        ) || lower.contains("/ghostex.app/contents/macos/ghostex")
        {
            singles.push(("Ghostex app", proc));
        } else {
            other.push(proc);
        }
    }

    let mut children: Vec<ResourceChild> = Vec::new();
    for (label, proc) in &singles {
        children.push(ResourceChild {
            label: (*label).to_string(),
            subtitle: None,
            pid: Some(proc.pid),
            cpu: Some(proc.cpu),
            memory_mb: bytes_to_mb(proc.memory_bytes),
            swap_mb: (proc.swap_bytes > 0).then(|| bytes_to_mb(proc.swap_bytes)),
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }
    for (agent, its) in &shared {
        let swap: u64 = its.iter().map(|p| p.swap_bytes).sum();
        children.push(ResourceChild {
            label: format!("{agent} for all Native chats"),
            subtitle: Some(format!("{} processes", its.len())),
            pid: None,
            cpu: Some(its.iter().map(|p| p.cpu).sum()),
            memory_mb: bytes_to_mb(its.iter().map(|p| p.memory_bytes).sum()),
            swap_mb: (swap > 0).then(|| bytes_to_mb(swap)),
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }
    if !helpers.is_empty() {
        children.push(ResourceChild {
            label: "Browser helpers".to_string(),
            subtitle: Some(format!("{} processes", helpers.len())),
            pid: None,
            cpu: Some(helpers.iter().map(|p| p.cpu).sum()),
            memory_mb: bytes_to_mb(helpers.iter().map(|p| p.memory_bytes).sum()),
            swap_mb: {
                let s: u64 = helpers.iter().map(|p| p.swap_bytes).sum();
                (s > 0).then(|| bytes_to_mb(s))
            },
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }
    if !other.is_empty() {
        children.push(ResourceChild {
            label: "Other".to_string(),
            subtitle: Some(format!("{} processes", other.len())),
            pid: None,
            cpu: Some(other.iter().map(|p| p.cpu).sum()),
            memory_mb: bytes_to_mb(other.iter().map(|p| p.memory_bytes).sum()),
            swap_mb: None,
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }
    children.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut parts: Vec<String> = Vec::new();
    if singles.iter().any(|(l, _)| *l == "Ghostex app") {
        parts.push("App".to_string());
    }
    if singles.iter().any(|(l, _)| *l == "gxserver") {
        parts.push("server".to_string());
    }
    if !helpers.is_empty() {
        parts.push(if helpers.len() == 1 {
            "1 helper".to_string()
        } else {
            format!("{} helpers", helpers.len())
        });
    }
    let subtitle = if parts.is_empty() {
        format!("{} processes", procs.len())
    } else {
        parts.join(" · ")
    };

    ResourceRow {
        id: "ghostex-app".to_string(),
        kind: ResourceRowKind::App,
        title: "Ghostex".to_string(),
        subtitle,
        icon: "ghostex".to_string(),
        agent_id: None,
        project_id: None,
        project_title: None,
        session_id: None,
        owner_project_id: None,
        owner_session_id: None,
        owner_title: None,
        cpu: Some(total_cpu),
        memory_mb: total_mb,
        swap_mb,
        connectors_mb: 0.0,
        pids: procs.iter().map(|p| p.pid).collect(),
        members: Vec::new(),
        children,
        idle: false,
        native_chat: false,
        has_active_build: false,
        bloated: false,
        can_focus: false,
        can_stop_build: false,
        can_restart_agent: false,
        can_sleep: false,
        can_close: false,
        can_clean_tmp: false,
        can_open_tmp: false,
        stop_tooltip: None,
        restart_tooltip: None,
        clean_tooltip: None,
    }
}

fn build_other_apps_row(procs: &[&SampledProcess]) -> Option<ResourceRow> {
    let total_bytes: u64 = procs.iter().map(|p| p.memory_bytes).sum();
    if total_bytes < 5 * 1024 * 1024 {
        return None;
    }
    let total_mb = bytes_to_mb(total_bytes);
    let swap_mb = bytes_to_mb(procs.iter().map(|p| p.swap_bytes).sum());
    let total_cpu: f64 = procs.iter().map(|p| p.cpu).sum();

    // Group non-Ghostex processes by friendly app name (e.g. merge all Chrome helpers into "Chrome").
    let mut grouped: HashMap<String, Vec<&SampledProcess>> = HashMap::new();
    for &proc in procs {
        let name = friendly_other_app_name(proc);
        grouped.entry(name).or_default().push(proc);
    }
    let mut groups: Vec<(String, Vec<&SampledProcess>, u64, f64)> = grouped
        .into_iter()
        .map(|(name, list)| {
            let mem: u64 = list.iter().map(|p| p.memory_bytes).sum();
            let cpu: f64 = list.iter().map(|p| p.cpu).sum();
            (name, list, mem, cpu)
        })
        .collect();
    groups.sort_by(|a, b| b.2.cmp(&a.2));

    let subtitle_names: Vec<String> = groups
        .iter()
        .take(3)
        .map(|(name, _, _, _)| name.clone())
        .collect();
    let subtitle = if subtitle_names.is_empty() {
        format!("{} processes", procs.len())
    } else {
        subtitle_names.join(" · ")
    };

    let mut children: Vec<ResourceChild> = Vec::new();
    let mut rest_bytes = 0_u64;
    let mut rest_swap = 0_u64;
    let mut rest_cpu = 0.0_f64;
    let mut rest_count = 0usize;

    for (idx, (name, list, mem, cpu)) in groups.into_iter().enumerate() {
        if idx < 5 && mem >= 20 * 1024 * 1024 {
            let (pid, sub) = if list.len() == 1 {
                (Some(list[0].pid), None)
            } else {
                (None, Some(format!("{} processes", list.len())))
            };
            let s: u64 = list.iter().map(|p| p.swap_bytes).sum();
            children.push(ResourceChild {
                label: name,
                subtitle: sub,
                pid,
                cpu: Some(cpu),
                memory_mb: bytes_to_mb(mem),
                swap_mb: (s > 0).then(|| bytes_to_mb(s)),
                safe_to_clean: None,
                connector: false,
                owner_project_id: None,
                owner_session_id: None,
            });
        } else {
            rest_bytes = rest_bytes.saturating_add(mem);
            rest_swap = rest_swap.saturating_add(list.iter().map(|p| p.swap_bytes).sum::<u64>());
            rest_cpu += cpu;
            rest_count += list.len();
        }
    }
    children.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    if rest_count > 0 && rest_bytes >= 1024 * 1024 {
        children.push(ResourceChild {
            label: "Other".to_string(),
            subtitle: Some(format!("{rest_count} processes")),
            pid: None,
            cpu: Some(rest_cpu),
            memory_mb: bytes_to_mb(rest_bytes),
            swap_mb: (rest_swap > 0).then(|| bytes_to_mb(rest_swap)),
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }

    Some(ResourceRow {
        id: "other-apps".to_string(),
        kind: ResourceRowKind::App,
        title: "Other apps".to_string(),
        subtitle,
        icon: "desktop".to_string(),
        agent_id: None,
        project_id: None,
        project_title: None,
        session_id: None,
        owner_project_id: None,
        owner_session_id: None,
        owner_title: None,
        cpu: Some(total_cpu),
        memory_mb: total_mb,
        swap_mb,
        connectors_mb: 0.0,
        pids: procs.iter().map(|p| p.pid).collect(),
        members: Vec::new(),
        children,
        idle: false,
        native_chat: false,
        has_active_build: false,
        bloated: false,
        can_focus: false,
        can_stop_build: false,
        can_restart_agent: false,
        can_sleep: false,
        can_close: false,
        can_clean_tmp: false,
        can_open_tmp: false,
        stop_tooltip: None,
        restart_tooltip: None,
        clean_tooltip: None,
    })
}

fn build_sorted_process_children(
    procs: &[&SampledProcess],
    in_connectors: &HashSet<u32>,
) -> Vec<ResourceChild> {
    let mut mcp_procs: Vec<&SampledProcess> = Vec::new();
    let mut regular: Vec<&SampledProcess> = Vec::new();
    for &p in procs {
        if in_connectors.contains(&p.pid) {
            mcp_procs.push(p);
        } else {
            regular.push(p);
        }
    }
    regular.sort_by(|a, b| b.memory_bytes.cmp(&a.memory_bytes));

    let mut children: Vec<ResourceChild> = Vec::new();
    let mut rest_bytes = 0_u64;
    let mut rest_swap = 0_u64;
    let mut rest_cpu = 0.0_f64;
    let mut rest_count = 0usize;

    for (idx, proc) in regular.into_iter().enumerate() {
        if idx < 10 {
            children.push(ResourceChild {
                label: plain_process_label(proc),
                subtitle: None,
                pid: Some(proc.pid),
                cpu: Some(proc.cpu),
                memory_mb: bytes_to_mb(proc.memory_bytes),
                swap_mb: (proc.swap_bytes > 0).then(|| bytes_to_mb(proc.swap_bytes)),
                safe_to_clean: None,
                connector: false,
                owner_project_id: None,
                owner_session_id: None,
            });
        } else {
            rest_bytes = rest_bytes.saturating_add(proc.memory_bytes);
            rest_swap = rest_swap.saturating_add(proc.swap_bytes);
            rest_cpu += proc.cpu;
            rest_count += 1;
        }
    }
    if mcp_procs.len() >= 2 {
        let mem: u64 = mcp_procs.iter().map(|p| p.memory_bytes).sum();
        let swap: u64 = mcp_procs.iter().map(|p| p.swap_bytes).sum();
        let cpu: f64 = mcp_procs.iter().map(|p| p.cpu).sum();
        children.push(ResourceChild {
            label: "MCP tools".to_string(),
            subtitle: Some(format!("{} processes", mcp_procs.len())),
            pid: None,
            cpu: Some(cpu),
            memory_mb: bytes_to_mb(mem),
            swap_mb: (swap > 0).then(|| bytes_to_mb(swap)),
            safe_to_clean: None,
            connector: true,
            owner_project_id: None,
            owner_session_id: None,
        });
    } else {
        for proc in mcp_procs {
            children.push(ResourceChild {
                label: plain_process_label(proc),
                subtitle: None,
                pid: Some(proc.pid),
                cpu: Some(proc.cpu),
                memory_mb: bytes_to_mb(proc.memory_bytes),
                swap_mb: (proc.swap_bytes > 0).then(|| bytes_to_mb(proc.swap_bytes)),
                safe_to_clean: None,
                connector: true,
                owner_project_id: None,
                owner_session_id: None,
            });
        }
    }
    if rest_count > 0 {
        children.push(ResourceChild {
            label: "Other".to_string(),
            subtitle: Some(format!("{rest_count} processes")),
            pid: None,
            cpu: Some(rest_cpu),
            memory_mb: bytes_to_mb(rest_bytes),
            swap_mb: (rest_swap > 0).then(|| bytes_to_mb(rest_swap)),
            safe_to_clean: None,
            connector: false,
            owner_project_id: None,
            owner_session_id: None,
        });
    }
    children.sort_by(|a, b| {
        b.memory_mb
            .partial_cmp(&a.memory_mb)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    children
}

pub(super) fn plain_process_label(proc: &SampledProcess) -> String {
    let exe = proc.exe_name.as_str();
    if exe == "rustc" {
        if let Some(crate_name) = extract_flag_value(&proc.command, "--crate-name") {
            return format!("rustc {crate_name}");
        }
        return "rustc".to_string();
    }
    if exe == "cargo" {
        let sub = proc
            .command
            .split_whitespace()
            .skip(1)
            .find(|w| !w.starts_with('-') && !w.starts_with('+'))
            .unwrap_or("build");
        return format!("cargo {sub}");
    }
    if matches!(exe, "node" | "bun" | "deno" | "python" | "python3") {
        if let Some(script) = proc
            .command
            .split_whitespace()
            .skip(1)
            .find(|w| !w.starts_with('-'))
        {
            let name = Path::new(script)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(exe)
                .trim_end_matches(".js")
                .trim_end_matches(".mjs")
                .trim_end_matches(".cjs")
                .trim_end_matches(".py");
            if !name.is_empty() && name != "cli" && name != "index" {
                return name.to_string();
            }
        }
    }
    exe.to_string()
}

fn extract_flag_value<'a>(command: &'a str, flag: &str) -> Option<&'a str> {
    let mut parts = command.split_whitespace();
    while let Some(part) = parts.next() {
        if part == flag {
            return parts.next().filter(|s| !s.is_empty());
        }
        if let Some(rest) = part.strip_prefix(flag).and_then(|r| r.strip_prefix('=')) {
            if !rest.is_empty() {
                return Some(rest);
            }
        }
    }
    None
}

fn plain_build_title(group: &[&SampledProcess], detached: bool) -> String {
    let has = |needle: &str| {
        group.iter().any(|p| {
            let exe = p.exe_name.to_ascii_lowercase();
            let cmd = p.command.to_ascii_lowercase();
            exe == needle || cmd.contains(needle)
        })
    };
    if detached
        && (has("xtask rebuild")
            || has("xtask start")
            || has("preparebuild")
            || has("build-linux-rust")
            || has("build-macos-app"))
    {
        return "Background rebuild".to_string();
    }
    if has("rustc") || has("cargo") || has("clippy") {
        return "Rust build".to_string();
    }
    if has("vitest") {
        return "Vitest tests".to_string();
    }
    if has("vite") {
        return "Vite server".to_string();
    }
    if has("next") {
        return "Next.js build".to_string();
    }
    if has("tsc") || has("tsgo") {
        return "TypeScript check".to_string();
    }
    if has("zig") {
        return "Zig build".to_string();
    }
    if has("cmake") || has("ninja") || has("clang") || has("gcc") || has("cc1plus") {
        return "C++ build".to_string();
    }
    if has("jest") || has("pytest") || has("playwright") {
        return "Test run".to_string();
    }
    if has("docker") {
        return "Docker build".to_string();
    }
    if has("webpack") || has("esbuild") || has("rollup") || has("turbopack") {
        return "JS bundler".to_string();
    }
    if detached {
        return "Background command".to_string();
    }
    let name = group
        .first()
        .map(|p| plain_process_label(p))
        .unwrap_or_else(|| "Command".to_string());
    format!("{name} command")
}

fn primary_tool_word(group: &[&SampledProcess]) -> String {
    for needle in [
        "cargo", "rustc", "zig", "vite", "vitest", "next", "bun", "npm", "pnpm", "tsc", "cmake",
        "ninja", "go", "pytest", "docker", "node",
    ] {
        if group
            .iter()
            .any(|p| p.exe_name.eq_ignore_ascii_case(needle))
        {
            return needle.to_string();
        }
    }
    group
        .first()
        .map(|p| p.exe_name.clone())
        .unwrap_or_else(|| "command".to_string())
}

fn build_stop_tooltip(group: &[&SampledProcess], detached: bool, total_mb: f64) -> String {
    let mem = format_mb_compact(total_mb);
    if detached {
        return format!(
            "Ends the detached build ({} processes), freeing {mem}. Its agent keeps running and is told.",
            group.len()
        );
    }
    let rustc_count = group.iter().filter(|p| p.exe_name == "rustc").count();
    if rustc_count > 0 {
        let noun = if rustc_count == 1 {
            "compiler"
        } else {
            "compilers"
        };
        return format!(
            "Ends cargo and its {rustc_count} {noun}, freeing {mem}. The agent keeps running and is told."
        );
    }
    let tool = primary_tool_word(group);
    if group.len() > 1 {
        format!(
            "Ends {tool} and {} child processes, freeing {mem}. The agent keeps running and is told.",
            group.len() - 1
        )
    } else {
        format!("Ends {tool}, freeing {mem}. The agent keeps running and is told.")
    }
}

/// True when a subtree contains an MCP helper (even behind a shell wrapper) and is not a compiler/build.
fn subtree_is_mcp(group: &[&SampledProcess]) -> bool {
    !group.is_empty() && !group_is_build_like(group) && group.iter().any(|p| is_mcp_helper(p))
}

fn should_extract_as_build(subtree: &[&SampledProcess], bytes: u64) -> bool {
    if subtree.is_empty() || bytes < EXTRACT_ATTACHED_BUILD_BYTES {
        return false;
    }
    // Never extract the agent binary itself or MCP subtrees (including shell-wrapped MCP servers) into BUILDS.
    if subtree_is_mcp(subtree)
        || subtree
            .iter()
            .all(|p| is_mcp_helper(p) || is_agent_binary(p))
    {
        return false;
    }
    group_is_build_like(subtree) || bytes >= 300 * 1024 * 1024
}

fn group_is_build_like(group: &[&SampledProcess]) -> bool {
    group.iter().any(|p| {
        let exe = p.exe_name.to_ascii_lowercase();
        let cmd = p.command.to_ascii_lowercase();
        matches!(
            exe.as_str(),
            "cargo"
                | "rustc"
                | "ld"
                | "ld.lld"
                | "lld"
                | "mold"
                | "zig"
                | "cc"
                | "c++"
                | "clang"
                | "clang++"
                | "gcc"
                | "g++"
                | "cc1"
                | "cc1plus"
                | "cmake"
                | "ninja"
                | "make"
                | "go"
                | "tsc"
                | "tsgo"
                | "esbuild"
                | "vitest"
                | "vite"
                | "jest"
                | "pytest"
                | "webpack"
                | "next"
                | "docker"
        ) || cmd.contains("xtask ")
            || cmd.contains("preparebuild")
            || cmd.contains("vitest")
            || cmd.contains("vite ")
            || cmd.contains("next build")
            || cmd.contains("next dev")
    })
}

pub(super) fn is_mcp_helper(proc: &SampledProcess) -> bool {
    let exe = proc.exe_name.to_ascii_lowercase();
    let cmd = proc.command.to_ascii_lowercase();
    exe == "ghostex"
        || exe == "gx"
        || exe == "cua-driver"
        || cmd.contains("-mcp")
        || cmd.contains("mcp-")
        || cmd.contains("/mcp/")
        || cmd.contains("chrome-devtools")
        || cmd.contains("modelcontextprotocol")
}

pub(super) fn is_agent_binary(proc: &SampledProcess) -> bool {
    let exe = proc.exe_name.to_ascii_lowercase();
    matches!(
        exe.as_str(),
        "claude"
            | "codex"
            | "agy"
            | "antigravity"
            | "opencode"
            | "pi"
            | "gemini"
            | "copilot"
            | "grok"
            | "hermes"
    )
}

pub(crate) fn is_ghostex_core_process(proc: &SampledProcess) -> bool {
    let own = std::process::id();
    if proc.pid == own {
        return true;
    }
    let exe = proc.exe_name.to_ascii_lowercase();
    let cmd = proc.command.to_ascii_lowercase();
    // A chat's own tool server runs from inside the app's folder too; it belongs to its chat.
    if is_ghostex_web_process(&proc.command) || is_ghostex_tool_server(proc) {
        return false;
    }
    if matches!(
        exe.as_str(),
        "gxserver"
            | "gxserver.exe"
            | "ghostex-gpui"
            | "ghostex-gpui.exe"
            | "ghostex-gpui-cef-helper"
            | "ghostex-gpui-cef-helper.exe"
            | "ghostex.exe"
    ) {
        return true;
    }
    if cmd.contains("/ghostex.app/contents/") || cmd.contains("/ghostex-dev.app/contents/") {
        // CDXC:Resources 2026-12-28 WHY: a Mac runs every Native chat's host as `Ghostex.app/…/gxserver/bin/ghostex acp-host`. Counted as the app, it cut the walk from the session to its agent, so those chats had no row under Agents and their memory sat under Other apps.
        return !cmd.contains("/bin/zmx")
            && !cmd.contains("/bin/ghostex")
            && !cmd.contains("/cli/ghostex");
    }
    // Linux install under /opt/ghostex/ (but exclude CLI tools and zmx daemons).
    if cmd.starts_with("/opt/ghostex/") {
        return !cmd.contains("/bin/zmx") && !cmd.contains("/bin/ghostex");
    }
    // Linux main binary named `Ghostex` (capital G) vs CLI `ghostex`.
    if proc.exe_name == "Ghostex" {
        return true;
    }
    is_cef_helper(proc)
}

fn is_cef_helper(proc: &SampledProcess) -> bool {
    let cmd = proc.command.to_ascii_lowercase();
    (cmd.contains("--type=renderer")
        || cmd.contains("--type=gpu-process")
        || cmd.contains("--type=utility")
        || cmd.contains("--type=zygote"))
        && cmd
            .split_whitespace()
            .next()
            .is_some_and(|first| first.contains("ghostex"))
}

fn is_ghostex_web_process(command: &str) -> bool {
    let mut args = command.split_whitespace();
    let exe = args
        .next()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    matches!(exe, "ghostex" | "gx" | "ghostex.exe" | "gx.exe") && args.next() == Some("web")
}

fn zmx_session_name(command: &str) -> Option<&str> {
    let mut args = command.split_whitespace();
    let exe = Path::new(args.next()?).file_name()?.to_str()?;
    if !matches!(exe, "zmx" | "zmx.exe")
        || !matches!(args.next()?, "run" | "attach" | "watch-title")
    {
        return None;
    }
    args.next()
}

fn is_zmx_daemon(command: &str, zmx_name: &str) -> bool {
    let mut args = command.split_whitespace();
    let Some(exe) = args
        .next()
        .and_then(|p| Path::new(p).file_name())
        .and_then(|n| n.to_str())
    else {
        return false;
    };
    matches!(exe, "zmx" | "zmx.exe") && args.next() == Some("run") && args.next() == Some(zmx_name)
}

fn resolve_agent_pid(
    tree: &[&SampledProcess],
    children_by_parent: &HashMap<u32, Vec<&SampledProcess>>,
    zmx_name: &str,
    hint: Option<u32>,
) -> Option<u32> {
    if let Some(pid) = hint {
        if tree.iter().any(|p| p.pid == pid) {
            return Some(pid);
        }
    }
    if let Some(proc) = tree.iter().find(|p| is_agent_binary(p)) {
        return Some(proc.pid);
    }
    let daemon = tree.iter().find(|p| is_zmx_daemon(&p.command, zmx_name))?;
    let shell = children_by_parent
        .get(&daemon.pid)?
        .iter()
        .min_by_key(|p| p.start)?;
    Some(
        children_by_parent
            .get(&shell.pid)?
            .iter()
            .min_by_key(|p| p.start)?
            .pid,
    )
}

fn descend_unclaimed<'a>(
    children_by_parent: &HashMap<u32, Vec<&'a SampledProcess>>,
    root: &'a SampledProcess,
    global_claimed: &HashSet<u32>,
    excluded: &HashSet<u32>,
    seen: &mut HashSet<u32>,
    out: &mut Vec<&'a SampledProcess>,
) {
    let mut stack = vec![root];
    while let Some(proc) = stack.pop() {
        if global_claimed.contains(&proc.pid)
            || excluded.contains(&proc.pid)
            || !seen.insert(proc.pid)
        {
            continue;
        }
        out.push(proc);
        if let Some(kids) = children_by_parent.get(&proc.pid) {
            stack.extend(kids.iter().copied());
        }
    }
}

fn descend_restricted<'a>(
    children_by_parent: &HashMap<u32, Vec<&'a SampledProcess>>,
    root: &'a SampledProcess,
    allowed: &HashSet<u32>,
    excluded: &HashSet<u32>,
    seen: &mut HashSet<u32>,
    out: &mut Vec<&'a SampledProcess>,
) {
    let mut stack = vec![root];
    while let Some(proc) = stack.pop() {
        if !allowed.contains(&proc.pid) || excluded.contains(&proc.pid) || !seen.insert(proc.pid) {
            continue;
        }
        out.push(proc);
        if let Some(kids) = children_by_parent.get(&proc.pid) {
            stack.extend(kids.iter().copied());
        }
    }
}

fn friendly_other_app_name(proc: &SampledProcess) -> String {
    let exe = proc.exe_name.to_ascii_lowercase();
    let cmd = proc.command.to_ascii_lowercase();
    if exe.contains("chrome") || cmd.contains("/google/chrome/") || cmd.contains("google chrome") {
        return "Chrome".to_string();
    }
    if exe.contains("chromium") {
        return "Chromium".to_string();
    }
    if exe.contains("firefox") {
        return "Firefox".to_string();
    }
    if exe.contains("safari") {
        return "Safari".to_string();
    }
    if exe == "hyprland" {
        return "Hyprland".to_string();
    }
    if exe == "quickshell" || exe == "qs" {
        return "quickshell".to_string();
    }
    if exe == "code" || cmd.contains("visual studio code") || cmd.contains("/vscode/") {
        return "VS Code".to_string();
    }
    if exe == "ghostty" {
        return "Ghostty".to_string();
    }
    if exe == "slack" {
        return "Slack".to_string();
    }
    if exe == "discord" {
        return "Discord".to_string();
    }
    if exe == "dockerd" || exe == "containerd" || exe.starts_with("docker") {
        return "Docker".to_string();
    }
    if exe == "spotify" {
        return "Spotify".to_string();
    }
    if exe == "obsidian" {
        return "Obsidian".to_string();
    }
    proc.exe_name.clone()
}

fn shorten_words(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out = String::new();
    for word in text.split_whitespace() {
        if out.is_empty() {
            if word.chars().count() > max_chars {
                return format!(
                    "{}…",
                    word.chars()
                        .take(max_chars.saturating_sub(1))
                        .collect::<String>()
                );
            }
            out.push_str(word);
        } else if out.chars().count() + 1 + word.chars().count() <= max_chars {
            out.push(' ');
            out.push_str(word);
        } else {
            break;
        }
    }
    out
}

fn join_plain_list(items: &[String]) -> String {
    match items.len() {
        0 => "safe temp files".to_string(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        _ => {
            let head = items[..items.len() - 1].join(", ");
            format!("{head} and {}", items[items.len() - 1])
        }
    }
}
