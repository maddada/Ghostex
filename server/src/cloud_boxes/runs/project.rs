//! Which project a folder belongs to, whether its agents may use boxes, and the card that asks.

use std::path::{Path, PathBuf};

use ghostex_gx_cloud::agentbox::{self, Place};
use ghostex_gx_protocol::approval::SensitiveAction;
use ghostex_gx_protocol::cloud_box::{CloudProviderConnectionState, CloudProviderId};
use serde_json::{json, Map, Value};

use super::project_ask;
use super::store::{self, Answer};
use crate::agentbox::run_boxes::Engine;
use crate::paths::GxserverPaths;
use crate::platform::git_program::own_git_command;
use crate::security::ActionRequest;

/// The folder a command was asked for in.
#[derive(Clone, Debug)]
pub(super) struct Project {
    /// Every worktree of a project has this one: the repository's own folder.
    pub(super) key: String,
    pub(super) name: String,
    /// The worktree's main folder, and where in it the caller is.
    pub(super) worktree: PathBuf,
    pub(super) folder: String,
    pub(super) branch: Option<String>,
}

pub(super) fn git(folder: &Path, args: &[&str]) -> Option<String> {
    let output = own_git_command(folder, args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn real_folder(cwd: &str) -> Answer<PathBuf> {
    let cwd = Path::new(cwd);
    Ok(cwd
        .is_absolute()
        .then(|| std::fs::canonicalize(cwd).ok())
        .flatten()
        .ok_or("Run this from a project's folder.")?)
}

/// The main folder of the worktree that `real` is in.
fn top_of(real: &Path) -> Answer<PathBuf> {
    let mut top = real.to_path_buf();
    // A folder inside a submodule belongs to the project around it.
    loop {
        top = git(&top, &["rev-parse", "--show-toplevel"])
            .map(PathBuf::from)
            .ok_or("This folder isn't a git project. A box gets a project's files through git, so run `git init` here first.")?;
        match git(&top, &["rev-parse", "--show-superproject-working-tree"]) {
            Some(around) if !around.is_empty() => top = PathBuf::from(around),
            _ => return Ok(top),
        }
    }
}

/// [`Project::worktree`] alone, for half the git calls of [`of_folder`].
pub(super) fn worktree_of_folder(cwd: &str) -> Answer<PathBuf> {
    top_of(&real_folder(cwd)?)
}

pub(super) fn of_folder(cwd: &str) -> Answer<Project> {
    let real = real_folder(cwd)?;
    let top = top_of(&real)?;
    let common = git(
        &top,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .and_then(|dir| std::fs::canonicalize(dir).ok())
    .ok_or("Git couldn't say which project this folder belongs to.")?;
    let named = if common.file_name().is_some_and(|name| name == ".git") {
        common.parent().unwrap_or(&common)
    } else {
        &common
    };
    Ok(Project {
        key: common.to_string_lossy().into_owned(),
        name: named
            .file_name()
            .map(|name| name.to_string_lossy().trim_end_matches(".git").to_string())
            .unwrap_or_else(|| "this project".to_string()),
        folder: real
            .strip_prefix(&top)
            .map(|inside| inside.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        branch: git(&top, &["symbolic-ref", "-q", "--short", "HEAD"]),
        worktree: top,
    })
}

pub(super) fn format_security_refusal(where_found: &str, word: &str) -> String {
    format!(
        "Nothing was sent: {where_found} matches \"{word}\", which looks like work on an unpublished security issue. Security fixes that aren't public stay on this computer. If this is public work (such as a public dependency bump), the user can run `ghostex cloud run --confirm-public` from their own terminal."
    )
}

/// Whole-word matcher for security/advisory markers so ordinary words like "invulnerable" or
/// "Postgres advisory lock" never trigger false positives. In branch/folder names
/// (`include_generic_security == true`), standalone "advisory"/"advisories" also match unless
/// immediately followed by "lock"/"locks".
pub(super) fn matched_security_word(
    text: &str,
    include_generic_security: bool,
) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    for (idx, word) in words.iter().enumerate() {
        match *word {
            "cve" => return Some("cve"),
            "cves" => return Some("cves"),
            "ghsa" => return Some("ghsa"),
            "vuln" => return Some("vuln"),
            "vulns" => return Some("vulns"),
            "vulnerable" => return Some("vulnerable"),
            "vulnerability" => return Some("vulnerability"),
            "vulnerabilities" => return Some("vulnerabilities"),
            "embargo" => return Some("embargo"),
            "embargoed" => return Some("embargoed"),
            "security" if include_generic_security => return Some("security"),
            "advisory" | "advisories" if include_generic_security => {
                let next_is_lock = matches!(words.get(idx + 1).copied(), Some("lock" | "locks"));
                if !next_is_lock {
                    return Some(if *word == "advisories" {
                        "advisories"
                    } else {
                        "advisory"
                    });
                }
            }
            _ => {}
        }
    }
    if words.contains(&"advisory") && words.contains(&"security") {
        return Some("security advisory");
    }
    None
}

/// Checks worktree name, branch name, unpushed commit subjects, and dirty file paths for
/// unpublished security/advisory markers, returning the offending item and matched word when
/// refused, or the dirty file list when clear.
pub(super) fn check_security_work_only(project: &Project) -> Answer<Vec<String>> {
    let folder = project
        .worktree
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(word) = matched_security_word(&folder, true) {
        return Err(format_security_refusal(
            &format!("worktree folder \"{folder}\""),
            word,
        ));
    }
    if let Some(branch) = project.branch.as_deref() {
        if let Some(word) = matched_security_word(branch, true) {
            return Err(format_security_refusal(
                &format!("branch \"{branch}\""),
                word,
            ));
        }
    }
    if let Some(subjects) = git(
        &project.worktree,
        &[
            "log",
            "--format=%s",
            "HEAD",
            "--not",
            "--remotes=origin",
            "-n",
            "20",
        ],
    ) {
        for subject in subjects.lines() {
            if let Some(word) = matched_security_word(subject, false) {
                return Err(format_security_refusal(
                    &format!("unpushed commit \"{subject}\""),
                    word,
                ));
            }
        }
    }
    let dirty = dirty_files(&project.worktree)?;
    for path in &dirty {
        if let Some(word) = matched_security_word(path, false) {
            return Err(format_security_refusal(
                &format!("changed file \"{path}\""),
                word,
            ));
        }
    }
    Ok(dirty)
}

/// True when `project.worktree` is the repository's primary checkout (`.git` is a directory) AND
/// the repository has at least one linked worktree under `.git/worktrees/` — i.e., a shared main
/// checkout alongside worker worktrees rather than a solo single-checkout repo
/// (CDXC:CloudBoxes 2026-12-27 SAF-1).
pub(super) fn is_shared_main_checkout(project: &Project) -> bool {
    let git_dir = project.worktree.join(".git");
    if !git_dir.is_dir() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(git_dir.join("worktrees")) else {
        return false;
    };
    entries.flatten().any(|entry| entry.path().is_dir())
}

/// Lists modified, staged, or untracked non-ignored files in `dir` that would be packed for upload
/// (excluding files already stripped by `kept_here`). Fails closed when `git status` cannot run
/// or exits non-zero so safety checks are never bypassed silently (CWE-636).
pub(super) fn dirty_files(dir: &Path) -> Answer<Vec<String>> {
    let output = own_git_command(
        dir,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .stdin(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .output()
    .map_err(|_| {
        "Nothing was sent: git couldn't check uncommitted changes in this folder.".to_string()
    })?;
    if !output.status.success() {
        return Err(
            "Nothing was sent: git status failed while checking uncommitted changes in this folder."
                .to_string(),
        );
    }
    let mut files = Vec::new();
    let mut parts = output.stdout.split(|b| *b == 0);
    while let Some(raw) = parts.next() {
        if raw.len() < 4 {
            continue;
        }
        let status = &raw[..2];
        // Rename/copy entries carry a second NUL-terminated path for the original filename.
        if matches!(status[0], b'R' | b'C') || matches!(status[1], b'R' | b'C') {
            let _ = parts.next();
        }
        let path = String::from_utf8_lossy(&raw[3..]).trim().to_string();
        if path.is_empty() {
            continue;
        }
        let is_untracked = status == b"??";
        if ghostex_gx_cloud::run_files::kept_here(&path, !is_untracked).is_some() {
            continue;
        }
        files.push(path);
    }
    Ok(files)
}

/// Whether a changed file path touches sensitive local security-boundary code (approvals, owner
/// keys, security gates, vault, pairing, secrets, or connectors).
fn is_security_boundary_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        "security_gates",
        "security/",
        "owner_keys",
        "owner-keys",
        "owner_approval",
        "vault",
        "pairing",
        "secret_requests",
        "connectors",
        "approvals",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn preview_paths(paths: &[String], max: usize) -> String {
    let shown: Vec<&str> = paths.iter().take(max).map(String::as_str).collect();
    if paths.len() > max {
        format!("{}, and {} more", shown.join(", "), paths.len() - max)
    } else {
        shown.join(", ")
    }
}

/// Validates that uploading `project` to a cloud box will not leak unpublished security work or
/// accidental uncommitted edits from the shared main checkout (CDXC:CloudBoxes 2026-12-27 SAF-1).
/// Returns the dirty file list so the run can log what uncommitted files are being uploaded.
pub(super) fn check_upload_safety(
    project: &Project,
    include_dirty: bool,
    confirm_public: bool,
) -> Answer<Vec<String>> {
    let dirty = if confirm_public {
        dirty_files(&project.worktree)?
    } else {
        check_security_work_only(project)?
    };
    if !dirty.is_empty() && !include_dirty {
        if is_shared_main_checkout(project) {
            return Err(format!(
                "Nothing was sent: the shared main checkout has {} uncommitted/untracked file{} ({}). Run from your own git worktree (`git worktree add`), or pass `--include-dirty` if every listed file is your own change and safe to upload.",
                dirty.len(),
                if dirty.len() == 1 { "" } else { "s" },
                preview_paths(&dirty, 8),
            ));
        }
        let sec_dirty: Vec<String> = dirty
            .iter()
            .filter(|p| is_security_boundary_path(p))
            .cloned()
            .collect();
        if !sec_dirty.is_empty() {
            return Err(format!(
                "Nothing was sent: uncommitted changes touch security-boundary files ({}). Commit them if they are public work, or pass `--include-dirty` to explicitly upload uncommitted edits.",
                preview_paths(&sec_dirty, 6),
            ));
        }
    }
    Ok(dirty)
}

/// Work on a security hole nobody may read about yet stays on this computer. Its worktree or branch
/// is named after it, which is all there is to see.
pub(super) fn is_security_work(project: &Project) -> bool {
    let folder = project
        .worktree
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    names_security_work(&folder) || project.branch.as_deref().is_some_and(names_security_work)
}

pub(super) fn names_security_work(name: &str) -> bool {
    matched_security_word(name, true).is_some()
}

/// Whether this computer's agents have boxes at all: Cloud Boxes is on and a service is connected.
pub(crate) fn can_run(paths: &GxserverPaths) -> bool {
    crate::agentbox::cloud_boxes_enabled() && !connected(paths).is_empty()
}

/// The services a run can use, in the order they are tried.
pub(super) fn connected(paths: &GxserverPaths) -> Vec<super::super::store::StoredProvider> {
    [
        CloudProviderId::Instabox,
        CloudProviderId::Agent37,
        CloudProviderId::Boat,
    ]
    .iter()
    .filter_map(|provider| {
        super::super::store::read_provider(paths, provider)
            .ok()
            .flatten()
    })
    .filter(|stored| {
        stored.row.state == CloudProviderConnectionState::Connected && stored.key_sealed.is_some()
    })
    .collect()
}

/// Whether the call is the user's own app, phone or terminal, which is their yes for the project.
/// Read on the request's own task: a blocking thread knows no caller.
///
/// CDXC:CloudBoxes 2026-12-25 WHY: `approval_for` runs before the call, and asks nothing when it can't
/// read the folder or AgentBox doesn't answer at that moment. The run finds both out anew, so a gate
/// that asked nothing let a run through that then allowed the project for good. So anyone else's run
/// needs the yes that was saved at the user's click (`project_ask.rs`).
pub(super) fn is_users_call() -> bool {
    use crate::audit::Actor;
    matches!(
        Actor::current(),
        Actor::Owner { .. }
            | Actor::PairedDevice { .. }
            | Actor::SharedToken {
                claimed_session: None
            }
    )
}

fn agentbox_engine(
    paths: &GxserverPaths,
    provider: Option<&CloudProviderId>,
) -> Answer<(Place, Engine)> {
    let place = provider
        .and_then(agentbox::place)
        .ok_or("Say --on agentbox for a box on this computer, or --on agentbox:<server> for one on a server of the user's.")?;
    let engine = Engine::at(paths, &place)?;
    Ok((place, engine))
}

/// Whether AgentBox can make a box where `provider` says.
pub(super) fn agentbox_ready(
    paths: &GxserverPaths,
    provider: Option<&CloudProviderId>,
) -> Answer<()> {
    agentbox_engine(paths, provider)?.1.installed()
}

/// The project as it is allowed at one place of AgentBox's. A yes for the paid services isn't one for
/// Docker on this computer or on a server of the user's, nor the other way round, and one for a server
/// is for its address: the same name may mean another server later.
pub(super) fn at_agentbox(
    paths: &GxserverPaths,
    mut project: Project,
    provider: Option<&CloudProviderId>,
) -> Answer<Project> {
    let (place, engine) = agentbox_engine(paths, provider)?;
    let at = match (&place, engine.address()) {
        (Place::Server(name), Some(address)) => format!("{name}={address}:"),
        _ => String::new(),
    };
    project.key = format!("{}:{at}{}", agentbox::PROVIDER, project.key);
    project.name = format!("{} ({})", project.name, place.label());
    Ok(project)
}

/// The card for a project's first AgentBox box at one place.
fn agentbox_card(project: &Project, place: &Place, address: &str) -> ActionRequest {
    let (what, detail) = match place {
        Place::Computer => (
            format!("Run {}'s commands in a box on this computer", project.name),
            "AgentBox makes the box in Docker here, free, with up to half of this computer's processors and memory.".to_string(),
        ),
        Place::Server(server) => (
            format!("Run {}'s commands on your server {server} ({address})", project.name),
            "AgentBox makes the box in Docker there. The project's files go to that server, and Ghostex can't count what it costs.".to_string(),
        ),
    };
    ActionRequest::new(SensitiveAction::UseCloudBoxes, what).detail(format!(
        "{detail} Files git ignores, .env files, keys and your sign-ins stay out of it. Only for code you trust: a harmful program could get out of a box in Docker and into the computer it runs on. You are asked once for this project."
    ))
}

/// Whether the project still needs the user's yes and they may be asked; the run says why not.
fn asks_about(paths: &GxserverPaths, key: &str) -> Option<bool> {
    let allowed = store::project(paths, key).ok()?.is_some();
    Some(!allowed && project_ask::refused_for(paths, key).is_none())
}

/// The approval a run action needs: the first one in a project. A higher daily limit is `raise.rs`.
///
/// CDXC:CloudBoxes 2026-12-25 DECISION:
/// User, on which projects may use the boxes: "ask per project". One card the first time an agent wants a box in a project; its other worktrees, chats and later runs never ask again.
pub(crate) fn approval_for(
    paths: &GxserverPaths,
    params: &Map<String, Value>,
) -> Option<ActionRequest> {
    let action = params.get("action").and_then(Value::as_str)?;
    match action {
        "runStart" | "runProject" => {
            if action == "runProject" && params.get("allowed") != Some(&json!(true)) {
                return None;
            }
            let project = of_folder(params.get("cwd").and_then(Value::as_str)?).ok()?;
            let include_dirty = params
                .get("includeDirty")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let provider = params
                .get("provider")
                .and_then(Value::as_str)
                .map(CloudProviderId::from_wire)
                .filter(|_| action == "runStart")
                .filter(agentbox::is);
            if provider.is_some() {
                let (place, engine) = agentbox_engine(paths, provider.as_ref()).ok()?;
                let there = at_agentbox(paths, project.clone(), provider.as_ref()).ok()?;
                if check_upload_safety(&project, include_dirty, false).is_err()
                    || !asks_about(paths, &there.key)?
                    || !engine.is_here()
                {
                    return None;
                }
                let card = agentbox_card(&project, &place, engine.address().unwrap_or_default());
                return Some(project_ask::about(&there, card));
            }
            let services = connected(paths);
            // A run that is refused anyway asks nothing. Allowing the project always does.
            let refused =
                services.is_empty() || check_upload_safety(&project, include_dirty, false).is_err();
            if (action == "runStart" && refused) || !asks_about(paths, &project.key)? {
                return None;
            }
            let services: Vec<&str> = match services.as_slice() {
                [] => vec!["the service you connect"],
                some => some.iter().map(|stored| stored.row.id.label()).collect(),
            };
            let card = ActionRequest::new(
                SensitiveAction::UseCloudBoxes,
                format!("Run {}'s heavy work on your cloud boxes", project.name),
            )
            .detail(format!(
                "The project's files go to your own account at {}. Files git ignores, .env files, keys and databases stay here. At most ${:.0} a day. You are asked once for this project.",
                services.join(" or "),
                super::limits::daily_limit(paths)
            ));
            Some(project_ask::about(&project, card))
        }
        _ => None,
    }
}

#[cfg(test)]
mod upload_safety_tests {
    use super::*;
    use std::process::Command;

    fn git_ok(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn upload_safety_inspects_nested_untracked_files_and_guards_main_and_security() {
        let root = tempfile::tempdir().expect("tempdir");
        let main_dir = root.path().join("repo");
        let wt_dir = root.path().join("wt-worker");
        std::fs::create_dir_all(&main_dir).unwrap();
        git_ok(&main_dir, &["init", "-b", "main"]);
        git_ok(&main_dir, &["config", "user.email", "t@ghostex.local"]);
        git_ok(&main_dir, &["config", "user.name", "Ghostex Test"]);
        std::fs::write(main_dir.join("README.md"), "# test\n").unwrap();
        git_ok(&main_dir, &["add", "README.md"]);
        git_ok(&main_dir, &["commit", "-m", "init"]);
        let main_proj = of_folder(main_dir.to_str().unwrap()).expect("main project");
        assert!(check_upload_safety(&main_proj, false, false).is_ok());

        // Solo main checkout (no linked worktrees): normal dirty files are allowed without friction,
        // while security-boundary dirty files are still refused unless include_dirty=true.
        std::fs::write(main_dir.join("README.md"), "# solo dirty\n").unwrap();
        assert!(check_upload_safety(&main_proj, false, false).is_ok());
        let solo_sec = main_dir.join("server/src/server/security_gates.rs");
        std::fs::create_dir_all(solo_sec.parent().unwrap()).unwrap();
        std::fs::write(&solo_sec, "// temp\n").unwrap();
        let err = check_upload_safety(&main_proj, false, false).unwrap_err();
        assert!(err.contains("security-boundary"), "{err}");
        assert!(check_upload_safety(&main_proj, true, false).is_ok());
        std::fs::remove_file(&solo_sec).unwrap();
        git_ok(&main_dir, &["checkout", "--", "README.md"]);

        // Once a linked worktree exists, the primary checkout is shared: dirty files on main are
        // refused by default (never suggesting `git stash`), and allowed with include_dirty=true.
        git_ok(
            &main_dir,
            &[
                "worktree",
                "add",
                "-b",
                "feat/advisory-lock",
                wt_dir.to_str().unwrap(),
            ],
        );
        let wt_proj = of_folder(wt_dir.to_str().unwrap()).expect("wt project");
        std::fs::write(main_dir.join("README.md"), "# shared dirty\n").unwrap();
        let err = check_upload_safety(&main_proj, false, false).unwrap_err();
        assert!(err.contains("shared main checkout"), "{err}");
        assert!(err.contains("--include-dirty"), "{err}");
        assert!(!err.to_lowercase().contains("stash"), "{err}");
        assert!(check_upload_safety(&main_proj, true, false).is_ok());

        // Ordinary unpushed commits naming "advisory lock" or "invulnerable" must NOT be refused.
        std::fs::write(wt_dir.join("README.md"), "# advisory lock\n").unwrap();
        git_ok(&wt_dir, &["add", "README.md"]);
        git_ok(
            &wt_dir,
            &["commit", "-m", "Use a Postgres advisory lock for the queue"],
        );
        std::fs::write(wt_dir.join("README.md"), "# invulnerable\n").unwrap();
        git_ok(&wt_dir, &["add", "README.md"]);
        git_ok(
            &wt_dir,
            &["commit", "-m", "Make the player invulnerable for 2 seconds"],
        );
        assert!(check_upload_safety(&wt_proj, false, false).is_ok());

        // Untracked security-boundary file inside a brand-new nested directory must not collapse to `server/`.
        let nested_sec = wt_dir.join("server/src/server/security_gates.rs");
        std::fs::create_dir_all(nested_sec.parent().unwrap()).unwrap();
        std::fs::write(&nested_sec, "// temp\n").unwrap();
        let err = check_upload_safety(&wt_proj, false, false).unwrap_err();
        assert!(err.contains("security-boundary"), "{err}");
        assert!(check_upload_safety(&wt_proj, true, false).is_ok());
        std::fs::remove_file(&nested_sec).unwrap();

        // Untracked embargoed CVE file names exact file + word, and user confirm_public can override.
        let nested_cve = wt_dir.join("notes/cve-2026-9999.md");
        std::fs::create_dir_all(nested_cve.parent().unwrap()).unwrap();
        std::fs::write(&nested_cve, "embargoed\n").unwrap();
        let err = check_upload_safety(&wt_proj, true, false).unwrap_err();
        assert!(err.contains("notes/cve-2026-9999.md"), "{err}");
        assert!(err.contains("\"cve\""), "{err}");
        assert!(err.contains("--confirm-public"), "{err}");
        assert!(check_upload_safety(&wt_proj, true, true).is_ok());
        std::fs::remove_file(&nested_cve).unwrap();

        // Unpushed commit mentioning a public GHSA names the commit + word, and confirm_public allows it.
        std::fs::write(wt_dir.join("README.md"), "# dep bump\n").unwrap();
        git_ok(&wt_dir, &["add", "README.md"]);
        git_ok(
            &wt_dir,
            &["commit", "-m", "Bump dependency for GHSA-abcd-1234"],
        );
        let err = check_upload_safety(&wt_proj, false, false).unwrap_err();
        assert!(err.contains("Bump dependency for GHSA-abcd-1234"), "{err}");
        assert!(err.contains("\"ghsa\""), "{err}");
        assert!(check_upload_safety(&wt_proj, false, true).is_ok());

        // Branch/folder advisory names still block unless immediately followed by lock/locks,
        // and vulnerable/vulns/cves are caught while invulnerable stays allowed.
        assert_eq!(
            matched_security_word("advisory-fix-1", true),
            Some("advisory")
        );
        assert_eq!(
            matched_security_word("fix/zbus-advisory", true),
            Some("advisory")
        );
        assert_eq!(
            matched_security_word("ghostex/w854-quickjs-advisory", true),
            Some("advisory")
        );
        assert_eq!(
            matched_security_word("my-advisories", true),
            Some("advisories")
        );
        assert_eq!(matched_security_word("feat/advisory-lock", true), None);
        assert_eq!(
            matched_security_word("feat/postgres-advisory-locks", true),
            None
        );
        assert_eq!(
            matched_security_word("Use a Postgres advisory lock", false),
            None
        );
        assert_eq!(
            matched_security_word("Make the player invulnerable for 2 seconds", false),
            None
        );
        assert_eq!(
            matched_security_word("Patch vulnerable parser", false),
            Some("vulnerable")
        );
        assert_eq!(matched_security_word("Fix two vulns", false), Some("vulns"));
        assert_eq!(matched_security_word("Audit old CVEs", false), Some("cves"));
    }
}
