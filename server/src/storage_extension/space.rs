//! "Ghostex space": what Ghostex and its agents left on this computer, grouped as the Storage page
//! lists it (`/api/storageGhostexSpace`), with what each item is and whether it may go now.
//!
//! CDXC:Storage 2026-12-16 DECISION:
//! User, on what each cleanup may take (the Storage page's switches): build output (`target` beside a Cargo.toml, `node_modules`, `dist` and `build` beside a package.json, `.next` beside a next.config.*) only inside Ghostex worktrees nobody opened (no chat using it, no write) for `storageBuildOutputIdleDays`, never in a main checkout; test copies are `cargo xtask test-server` servers that are not running and unused for 7 days with their /tmp homes, and old versions of gxserver's own components (Collab, Easy Connect's helper, Storage) once the current one is installed; agent temp is Claude Code's `/tmp/claude-<uid>/<project>/<session>` folders whose chat is not open in Ghostex and that nothing wrote to for 7 days. Each of these is recoverable another way, so they are deleted, not moved to the Trash ("i don't like trash cuz it's not saving storage").
//! WHY: the desktop's own component installs (the Code editor's code-server, CEF) are left out: the desktop keeps an older one as its fallback until the new one installs (apps/desktop/src/component_store/store.rs `previous_install_for_platform`). Preview and smoke copies have no folder that holds only them, so they are left out too.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use ghostex_gx_protocol::storage_component::{GhostexSpace, SpaceGroup, SpaceItem, SpaceKind};

use super::worktrees::{self, Verdict};
use crate::server::AppState;

pub(super) const WORKTREES: &str = "worktrees";
pub(super) const BUILD_OUTPUT: &str = "buildOutput";
pub(super) const TEST_COPIES: &str = "testCopies";
pub(super) const AGENT_TEMP: &str = "agentTemp";
/// The groups a clean-up may take.
pub(super) const GROUPS: [&str; 4] = [WORKTREES, BUILD_OUTPUT, TEST_COPIES, AGENT_TEMP];
/// Live pages and their recordings, which go only when the user picks them (visual_pages/space.rs).
pub(super) const LIVE_PAGES: &str = "livePages";
const LIVE_PAGES_PATH: &str = "live-pages:";
const KEPT_LIVE_PAGES_PATH: &str = "live-pages-kept:";

const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Test copies and agent temp folders go once unused this long.
const LEFTOVER_DAYS: i64 = 7;
/// Folders a newest-write walk reads before it stops (a temp folder is small).
const WALK_LIMIT: usize = 20_000;

/// How an item goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Removal {
    /// Through the worktree rules (worktrees.rs).
    Worktree,
    /// The folder itself, deleted.
    Folder,
    /// A test server's folder and its /tmp home.
    TestServer { home: Option<PathBuf> },
    /// The project's Live pages that are not needed any more, with their recordings.
    LivePages { project_id: String },
}

#[derive(Clone, Debug)]
pub(super) struct Candidate {
    pub(super) group: &'static str,
    pub(super) item: SpaceItem,
    pub(super) removal: Removal,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn mtime_ms(path: &Path) -> i64 {
    std::fs::symlink_metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

fn days_ago(ms: i64) -> i64 {
    now_ms().saturating_sub(ms) / DAY_MS
}

fn days_text(days: i64) -> String {
    if days == 1 {
        "1 day".to_string()
    } else {
        format!("{days} days")
    }
}

/// The newest write anywhere inside `root` (links are not followed).
fn newest_write_ms(root: &Path) -> i64 {
    let mut newest = mtime_ms(root);
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0;
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > WALK_LIMIT {
                return newest;
            }
            let Ok(meta) = entry.path().symlink_metadata() else {
                continue;
            };
            if let Ok(modified) = meta.modified() {
                if let Ok(elapsed) = modified.duration_since(std::time::UNIX_EPOCH) {
                    newest = newest.max(elapsed.as_millis() as i64);
                }
            }
            if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    newest
}

// ---- Worktrees and their build output -------------------------------------------------------

fn worktree_items(list: &[worktrees::Worktree]) -> Vec<Candidate> {
    list.iter()
        .map(|worktree| Candidate {
            group: WORKTREES,
            item: SpaceItem {
                path: worktree.path.clone(),
                title: worktree.name.clone(),
                detail: worktree.detail.clone(),
                kind: match worktree.verdict {
                    Verdict::Merged => SpaceKind::MergedWorktree,
                    Verdict::Idle => SpaceKind::IdleWorktree,
                    Verdict::Kept => SpaceKind::KeptWorktree,
                },
                bytes: 0,
                last_used_ms: worktree.last_used_ms,
                removable: worktree.verdict != Verdict::Kept,
            },
            removal: Removal::Worktree,
        })
        .collect()
}

/// The manifest that makes a build folder of this name, beside it.
fn made_by_manifest(folder: &Path) -> bool {
    let Some(parent) = folder.parent() else {
        return false;
    };
    let name = folder
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    match name.as_str() {
        "target" => parent.join("Cargo.toml").is_file(),
        "node_modules" | "dist" | "build" => parent.join("package.json").is_file(),
        ".next" => ["js", "mjs", "cjs", "ts"]
            .iter()
            .any(|extension| parent.join(format!("next.config.{extension}")).is_file()),
        _ => false,
    }
}

const BUILD_NAMES: [&str; 5] = ["target", "node_modules", "dist", "build", ".next"];
/// How deep inside a worktree build folders are looked for.
const BUILD_DEPTH: usize = 5;

fn build_folders(worktree: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![(worktree.to_path_buf(), 0_usize)];
    while let Some((folder, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ".git" {
                continue;
            }
            if BUILD_NAMES.contains(&name.as_str()) {
                if made_by_manifest(&path) {
                    found.push(path);
                    continue;
                }
                // A `node_modules` nobody's manifest made is still never walked into.
                if name == "node_modules" || name == "target" {
                    continue;
                }
            }
            if depth + 1 < BUILD_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
    found.sort();
    found
}

fn build_output_items(list: &[worktrees::Worktree], idle_days: u64) -> Vec<Candidate> {
    let mut items = Vec::new();
    for worktree in list {
        // A worktree that may go whole takes its build output with it.
        if worktree.busy || worktree.verdict != Verdict::Kept {
            continue;
        }
        let idle = days_ago(worktree.last_used_ms);
        if idle < idle_days as i64 {
            continue;
        }
        let root = Path::new(&worktree.path);
        for folder in build_folders(root) {
            let relative = folder
                .strip_prefix(root)
                .map(|relative| relative.display().to_string())
                .unwrap_or_default();
            items.push(Candidate {
                group: BUILD_OUTPUT,
                item: SpaceItem {
                    path: folder.display().to_string(),
                    title: format!("{}/{relative}", worktree.name),
                    detail: format!("build output · worktree unused {}", days_text(idle)),
                    kind: SpaceKind::BuildOutput,
                    bytes: 0,
                    last_used_ms: worktree.last_used_ms,
                    removable: true,
                },
                removal: Removal::Folder,
            });
        }
    }
    items
}

// ---- Test copies -----------------------------------------------------------------------------

fn test_servers_root() -> PathBuf {
    super::volume::home().join(".local/share/agent-work/Ghostex/test-servers")
}

#[cfg(unix)]
fn uid() -> String {
    unsafe { libc::getuid() }.to_string()
}

#[cfg(not(unix))]
fn uid() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

#[cfg(unix)]
fn pid_alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

#[cfg(not(unix))]
fn pid_alive(_pid: i32) -> bool {
    true
}

/// A test server's /tmp home, only in the spelling `cargo xtask test-server` makes it and only while
/// it is a real folder of this user.
fn test_server_home(name: &str, recorded: Option<&str>) -> Option<PathBuf> {
    let home = PathBuf::from(format!("/tmp/gxts-{}-{name}", uid()));
    if recorded != Some(home.to_string_lossy().as_ref()) {
        return None;
    }
    let meta = home.symlink_metadata().ok()?;
    if !meta.is_dir() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if meta.uid().to_string() != uid() {
            return None;
        }
    }
    Some(home)
}

fn test_server_items() -> Vec<Candidate> {
    let Ok(entries) = std::fs::read_dir(test_servers_root()) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let folder = entry.path();
        if !folder.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(record) = std::fs::read_to_string(folder.join("test-server.json")) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<serde_json::Value>(&record) else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if record.get("name").and_then(serde_json::Value::as_str) != Some(name.as_str()) {
            continue;
        }
        let running = std::fs::read_to_string(folder.join("gxserver.pid"))
            .ok()
            .and_then(|pid| pid.trim().parse::<i32>().ok())
            .is_some_and(pid_alive);
        let kept = folder.join("keep").exists();
        let last_used = ["last-used", "test-server.json"]
            .iter()
            .map(|file| mtime_ms(&folder.join(file)))
            .max()
            .unwrap_or(0);
        let idle = days_ago(last_used);
        let home = test_server_home(
            &name,
            record.get("home").and_then(serde_json::Value::as_str),
        );
        let (removable, detail) = if running {
            (false, "running".to_string())
        } else if kept {
            (false, "marked keep".to_string())
        } else if idle < LEFTOVER_DAYS {
            (false, format!("stopped · used {} ago", days_text(idle)))
        } else {
            (true, format!("stopped · unused {}", days_text(idle)))
        };
        items.push(Candidate {
            group: TEST_COPIES,
            item: SpaceItem {
                path: folder.display().to_string(),
                title: format!("Test server {name}"),
                detail,
                kind: SpaceKind::TestCopy,
                bytes: 0,
                last_used_ms: last_used,
                removable,
            },
            removal: Removal::TestServer { home },
        });
    }
    items
}

/// gxserver's own components (`<components>/<name>/<version>/<platform>`).
const OWN_COMPONENTS: [(&str, &str); 3] = [
    ("collab", "Collab"),
    ("tailcat", "Easy Connect"),
    ("storage", "Storage"),
];

fn old_component_items() -> Vec<Candidate> {
    let mut items = Vec::new();
    for (name, title) in OWN_COMPONENTS {
        let Some(sealed) = crate::components::sealed(name) else {
            continue;
        };
        let root = crate::components::component_root(name);
        // Only once the current one is in place.
        if !root
            .join(&sealed.component_version)
            .join(crate::components::platform_dir())
            .is_dir()
        {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let version = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if version.starts_with('.')
                || version == "dev"
                || version == sealed.component_version
                || !path.symlink_metadata().is_ok_and(|meta| meta.is_dir())
            {
                continue;
            }
            items.push(Candidate {
                group: TEST_COPIES,
                item: SpaceItem {
                    path: path.display().to_string(),
                    title: format!("{title} {version}"),
                    detail: format!("an older version · {} is in use", sealed.component_version),
                    kind: SpaceKind::TestCopy,
                    bytes: 0,
                    last_used_ms: mtime_ms(&path),
                    removable: true,
                },
                removal: Removal::Folder,
            });
        }
    }
    items
}

// ---- Agent temp ------------------------------------------------------------------------------

/// Claude Code's temp folders: `/tmp/claude-<uid>`, and the system temp folder's (macOS `$TMPDIR`).
fn claude_temp_roots() -> Vec<PathBuf> {
    let name = format!("claude-{}", uid());
    let mut roots = vec![
        PathBuf::from("/tmp").join(&name),
        std::env::temp_dir().join(&name),
    ];
    if cfg!(target_os = "macos") {
        roots.push(PathBuf::from("/private/tmp").join(&name));
    }
    let mut seen = HashSet::new();
    roots
        .into_iter()
        .filter(|root| root.is_dir())
        .filter(|root| seen.insert(std::fs::canonicalize(root).unwrap_or_else(|_| root.clone())))
        .collect()
}

/// The agent session ids of every chat Ghostex has open (any not closed).
fn open_agent_sessions(state: &AppState) -> Option<HashSet<String>> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let repository = crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
    let sessions = repository.list_sessions_excluding_stopped(None).ok()?;
    Some(
        sessions
            .iter()
            .filter_map(|session| {
                session
                    .pointer("/runtimeSettings/agentSessionId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .collect(),
    )
}

/// A Claude session id: a UUID (8-4-4-4-12 hex digits).
fn is_claude_session_id(name: &str) -> bool {
    let parts: Vec<&str> = name.split('-').collect();
    parts.iter().map(|part| part.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|part| part.chars().all(|ch| ch.is_ascii_hexdigit()))
}

fn agent_temp_items(state: &AppState) -> Vec<Candidate> {
    // Without the list of open chats nothing here may go.
    let Some(open) = open_agent_sessions(state) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for root in claude_temp_roots() {
        let Ok(projects) = std::fs::read_dir(&root) else {
            continue;
        };
        for project in projects.flatten() {
            // Claude names these after the chat's folder (`-home-me-repo`); anything else in here
            // is a folder an agent made for itself (a scratch repo), not a chat's temp files.
            if !project.file_name().to_string_lossy().starts_with('-')
                || !project
                    .path()
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.is_dir())
            {
                continue;
            }
            let Ok(sessions) = std::fs::read_dir(project.path()) else {
                continue;
            };
            for session in sessions.flatten() {
                let path = session.path();
                if !path.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
                    continue;
                }
                let session_id = session.file_name().to_string_lossy().to_string();
                if !is_claude_session_id(&session_id) || open.contains(&session_id) {
                    continue;
                }
                let newest = newest_write_ms(&path);
                let idle = days_ago(newest);
                if idle < LEFTOVER_DAYS {
                    continue;
                }
                items.push(Candidate {
                    group: AGENT_TEMP,
                    item: SpaceItem {
                        path: path.display().to_string(),
                        title: format!(
                            "{} · {}",
                            project
                                .file_name()
                                .to_string_lossy()
                                .trim_start_matches('-'),
                            session_id.chars().take(8).collect::<String>()
                        ),
                        detail: format!("a chat's temp files · untouched {}", days_text(idle)),
                        kind: SpaceKind::AgentTemp,
                        bytes: 0,
                        last_used_ms: newest,
                        removable: true,
                    },
                    removal: Removal::Folder,
                });
            }
        }
    }
    items
}

// ---- Live pages ------------------------------------------------------------------------------

/// Whether `path` names a project's Live pages.
pub(super) fn is_live_pages(path: &str) -> bool {
    path.starts_with(LIVE_PAGES_PATH) || path.starts_with(KEPT_LIVE_PAGES_PATH)
}

fn project_names(state: &AppState) -> HashMap<String, String> {
    crate::storage::open_gxserver_database(&state.paths)
        .ok()
        .and_then(|db| {
            crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str())
                .list_projects_without_session_history()
                .ok()
        })
        .unwrap_or_default()
        .iter()
        .filter_map(|project| {
            Some((
                project["projectId"].as_str()?.to_string(),
                project["name"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// What an approval says of `path`: a folder as it is, a project's Live pages by its name.
pub(super) fn path_in_words(state: &AppState, path: &str) -> String {
    let Some(id) = path.strip_prefix(LIVE_PAGES_PATH) else {
        return path.to_string();
    };
    match project_names(state).get(id) {
        Some(name) => format!("the Live pages of {name}"),
        None => "the Live pages of projects no longer here".to_string(),
    }
}

fn count(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn pages_text(group: &crate::visual_pages::space::PageGroup) -> String {
    let pages = count(group.pages, "page", "pages");
    match group.recordings {
        true => format!("{pages} with recordings"),
        false => pages,
    }
}

fn live_page_items(state: &AppState) -> Vec<Candidate> {
    let names = project_names(state);
    let mut items = Vec::new();
    for project in crate::visual_pages::space::pages_by_project(state) {
        let id = &project.project_id;
        let title = names
            .get(id)
            .cloned()
            .unwrap_or_else(|| "Projects no longer here".to_string());
        let mut add =
            |path: &str, detail: String, group: &crate::visual_pages::space::PageGroup| {
                items.push(Candidate {
                    group: LIVE_PAGES,
                    item: SpaceItem {
                        path: format!("{path}{id}"),
                        title: title.clone(),
                        detail,
                        kind: SpaceKind::LivePages,
                        bytes: group.bytes,
                        last_used_ms: group.newest_ms,
                        removable: path == LIVE_PAGES_PATH,
                    },
                    removal: Removal::LivePages {
                        project_id: id.clone(),
                    },
                });
            };
        if project.removable.pages > 0 {
            let newest = match days_ago(project.removable.newest_ms) {
                0 => "newest from today".to_string(),
                days => format!("newest {} old", days_text(days)),
            };
            add(
                LIVE_PAGES_PATH,
                format!("{} · {newest}", pages_text(&project.removable)),
                &project.removable,
            );
        }
        if project.kept.pages > 0 {
            let why: Vec<String> = [
                (project.kept_waiting, "waiting for you"),
                (project.kept_sending, "being sent to the agent"),
                (project.kept_starred, "starred"),
                (project.kept_shared, "shared with a link"),
                (project.kept_unreadable, "not readable"),
            ]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, why)| format!("{count} {why}"))
            .collect();
            add(
                KEPT_LIVE_PAGES_PATH,
                format!("{} kept · {}", pages_text(&project.kept), why.join(", ")),
                &project.kept,
            );
        }
    }
    items
}

// ---- The list --------------------------------------------------------------------------------

/// Every item of `groups` (the four a clean-up may take when empty), removable or not. Blocking.
pub(super) fn collect(state: &AppState, groups: &[String]) -> Vec<Candidate> {
    let wants = |group: &str| groups.is_empty() || groups.iter().any(|wanted| wanted == group);
    let worktree_days = super::settings::days(state, super::settings::WORKTREE_IDLE_DAYS);
    let build_days = super::settings::days(state, super::settings::BUILD_OUTPUT_IDLE_DAYS);
    let list = if wants(WORKTREES) || wants(BUILD_OUTPUT) {
        worktrees::list(state, worktree_days)
    } else {
        Vec::new()
    };
    let mut items = Vec::new();
    if wants(WORKTREES) {
        items.extend(worktree_items(&list));
    }
    if wants(BUILD_OUTPUT) {
        items.extend(build_output_items(&list, build_days));
    }
    if wants(TEST_COPIES) {
        items.extend(test_server_items());
        items.extend(old_component_items());
    }
    if wants(AGENT_TEMP) {
        items.extend(agent_temp_items(state));
    }
    // Never for an empty list, which a clean-up asks with.
    if groups.iter().any(|wanted| wanted == LIVE_PAGES) {
        items.extend(live_page_items(state));
    }
    items
}

/// Fills in each item's size and last write from the scanner; false without it. Live pages come
/// with their sizes.
pub(super) fn measure(state: &AppState, items: &mut [Candidate]) -> bool {
    // A test server's size is its record folder and its /tmp home together.
    let homes = |candidate: &Candidate| match &candidate.removal {
        Removal::TestServer { home: Some(home) } => Some(home.display().to_string()),
        _ => None,
    };
    let paths: Vec<String> = items
        .iter()
        .filter(|item| item.group != LIVE_PAGES)
        .flat_map(|item| std::iter::once(item.item.path.clone()).chain(homes(item)))
        .collect();
    let Some(sizes) = super::helper::sizes(state, paths) else {
        return false;
    };
    let by_path: HashMap<&str, (u64, i64)> = sizes
        .sizes
        .iter()
        .map(|size| (size.path.as_str(), (size.bytes, size.modified_ms)))
        .collect();
    for candidate in (items.iter_mut()).filter(|item| item.group != LIVE_PAGES) {
        let home = homes(candidate);
        candidate.item.bytes = std::iter::once(candidate.item.path.as_str())
            .chain(home.as_deref())
            .filter_map(|path| by_path.get(path).map(|(bytes, _)| *bytes))
            .sum();
    }
    true
}

fn group_title(id: &str) -> &'static str {
    match id {
        WORKTREES => "Worktrees",
        BUILD_OUTPUT => "Build output",
        TEST_COPIES => "Test copies",
        LIVE_PAGES => "Live pages and recordings",
        _ => "Agent temp files",
    }
}

fn assemble(items: Vec<Candidate>, sized: bool) -> GhostexSpace {
    let groups = GROUPS
        .iter()
        .chain(std::iter::once(&LIVE_PAGES))
        .map(|id| {
            let mut group_items: Vec<SpaceItem> = items
                .iter()
                .filter(|candidate| candidate.group == *id)
                .map(|candidate| candidate.item.clone())
                .collect();
            group_items.sort_by(|a, b| {
                b.removable
                    .cmp(&a.removable)
                    .then(b.bytes.cmp(&a.bytes))
                    .then(a.title.cmp(&b.title))
            });
            SpaceGroup {
                id: id.to_string(),
                title: group_title(id).to_string(),
                bytes: group_items.iter().map(|item| item.bytes).sum(),
                items: group_items,
            }
        })
        .collect();
    GhostexSpace {
        groups,
        sized,
        measured_at_ms: now_ms(),
    }
}

fn cached() -> &'static Mutex<Option<GhostexSpace>> {
    static CACHED: OnceLock<Mutex<Option<GhostexSpace>>> = OnceLock::new();
    CACHED.get_or_init(Mutex::default)
}

/// The last measured list goes stale after a removal or cleanup.
pub(super) fn forget() {
    *cached().lock().unwrap_or_else(PoisonError::into_inner) = None;
    super::scan::files_changed();
}

/// `/api/storageGhostexSpace`: the last list, or a new one when asked or when there is none. Live
/// pages are in it only with `live_pages`: an app from before them can't read their kind, and would
/// show no Ghostex space at all.
pub(super) async fn read(state: &Arc<AppState>, refresh: bool, live_pages: bool) -> GhostexSpace {
    let mut space = read_all(state, refresh).await;
    if !live_pages {
        space.groups.retain(|group| group.id != LIVE_PAGES);
    }
    space
}

async fn read_all(state: &Arc<AppState>, refresh: bool) -> GhostexSpace {
    if !refresh {
        if let Some(space) = cached()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            return space;
        }
    }
    let measure_state = state.clone();
    let space = tokio::task::spawn_blocking(move || {
        let groups: Vec<String> = GROUPS
            .iter()
            .chain(std::iter::once(&LIVE_PAGES))
            .map(|group| group.to_string())
            .collect();
        let mut items = collect(&measure_state, &groups);
        let sized = measure(&measure_state, &mut items);
        assemble(items, sized)
    })
    .await
    .unwrap_or_default();
    *cached().lock().unwrap_or_else(PoisonError::into_inner) = Some(space.clone());
    space
}
