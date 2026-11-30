//! Which sandbox Codex itself would run a chat's folder under, for a Keep default chat that
//! Ghostex has to start on one of its own deny profiles.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The profile a Keep default chat starts on when the user's own Codex profile is one they
/// defined themselves: it extends theirs and adds Ghostex's denies.
pub(super) const KEEP_CUSTOM_PROFILE: &str = "ghostex-keep";

/// The name Codex knows one of Ghostex's profiles by for one thread open.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding N1: Codex merges config tables across layers key by key, so a lower layer can add keys to a table a higher one defines. Ghostex's profiles had fixed names (`ghostex-ro`, `ghostex-ws`, ...), and a trusted project's `.codex/config.toml` holding `[permissions.ghostex-ro.filesystem]` with `"<home>" = "write"` made the home folder writable in a read-only chat, without naming a sandbox anywhere, in Keep default chats and in chats with a picked level alike. Each request that opens a thread gives the profile a name ending in 122 random bits (`fresh_profile_suffix`), so no file written beforehand can name it. The name was first on Codex's command line with the profile's table, one name for each start of Codex; both now travel only in the request that opens the thread (`thread_profile_config`), and a second request in the same start (the retry after an unarchive, the new thread after a resume that found no saved one) gets a name of its own. The plain names stay the host's own way to tell the profiles apart. A saved thread resumes under the new name because `thread/resume` always defines and names its profile (checked on codex-cli 0.172.0; without a name Codex refuses a thread whose saved profile no longer exists).
pub(super) fn profile_name(plain: &str, suffix: &str) -> String {
    format!("{plain}-{suffix}")
}

/// A new ending for [`profile_name`].
pub(super) fn fresh_profile_suffix() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Whether a project's own `.codex/config.toml` may widen the sandbox of these chats, as it does
/// in Codex. `false` lets a project layer only tighten it (see `pick_from_layers`).
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// The security review of this rule (PR #877, finding 2) asked whether a file inside the folder should be able to widen a chat Ghostex itself put on a deny profile: Codex's app-server trusts a folder by itself the first time a thread can write there, so "trusted project" is not a step the user took. The user's answer is open (Q247). Until it comes this is `false`, the tighter of the two, on the reviewer's advice: a project's config is still read, as the 2026-11-29 decision below asks, but it can only tighten these chats, so they can be tighter than Codex alone and never looser. If the answer is "match Codex", set it to `true`: that is the whole change (the guide's Native Codex paragraph says which it is).
pub(super) const PROJECT_CONFIG_MAY_RAISE: bool = false;

/// Files git keeps its links in are a line or two; Codex reads none above this size.
const MAX_GIT_LINK_FILE_BYTES: u64 = 64 * 1024;

/// The sandbox Codex's own config asks for in one folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CodexOwnSandbox {
    ReadOnly,
    Workspace,
    FullAccess,
    /// A profile the user defined under `[permissions]` and named in `default_permissions`.
    Custom(String),
}

impl CodexOwnSandbox {
    /// Read-only under workspace-write under full access; a profile of the user's own has no
    /// place in that order.
    fn rank(&self) -> Option<u8> {
        match self {
            Self::ReadOnly => Some(0),
            Self::Workspace => Some(1),
            Self::FullAccess => Some(2),
            Self::Custom(_) => None,
        }
    }
}

/// CDXC:AgentSandbox 2026-11-29 DECISION:
/// User (agent GUI picks, item 2): "Keep default sandbox: match Codex. Read the effective Codex config for the chat's folder (project config included) so Ghostex uses the same sandbox Codex itself would."
/// A Keep default chat that needs Ghostex's secret denies (No project, a gbot chat) cannot leave the sandbox to Codex: the denies live in Ghostex's own permission profiles, and naming one overrides whatever the user configured. Before this it asked `config/read` without a folder and took `ghostex-ws` for everything but `danger-full-access`, so a user or project `sandbox_mode = "read-only"` ran as workspace-write, a folder Codex had never been told to trust (read-only in Codex) ran as workspace-write, and that write access made Codex mark the folder trusted on its own.
/// The rule is Codex's own (`resolve_permission_config` and `default_builtin_permission_profile_name`, codex-rs 0.172): walk the config layers from lowest to highest, the highest layer naming `sandbox_mode` or `default_permissions` wins, and `default_permissions` wins inside one layer. With neither anywhere, a folder Codex has a trust entry for gets workspace-write and any other folder read-only. Then the managed limits apply (`limit_to_requirements`).
/// Which layers count: every layer `config/read` returns enabled for the chat's folder (system and managed files, the user's `config.toml`, and each `.codex/config.toml` between the folder and its repository root). Codex returns a project layer with a `disabledReason` until the user trusted that project, and those are skipped, so a repository cannot change the sandbox of a folder its user never trusted. The `sessionFlags` layer is skipped too: Native passes none of the user's flags, so it holds only Ghostex's own `-c` profiles. While `PROJECT_CONFIG_MAY_RAISE` is off a project layer changes the pick only to something tighter, so these chats can be tighter than Codex alone, never looser. Anything unreadable is read-only, never wider: a failed read, an answer without its layer list (the merged values there hide the user's own `default_permissions` behind Ghostex's flag), an unknown value.
/// SEE-ALSO: `spawn_and_init_codex` in driver_codex.rs picks the profile from this and checks it again once the thread is open; `restart_codex_until_settled` there keeps a turn from running while the answer still moves.
pub(super) fn codex_own_sandbox(
    config_read: &Value,
    requirements_read: &Value,
    cwd: &Path,
) -> CodexOwnSandbox {
    codex_own_sandbox_with(
        config_read,
        requirements_read,
        cwd,
        PROJECT_CONFIG_MAY_RAISE,
    )
}

/// [`codex_own_sandbox`] with the project rule spelled out.
pub(super) fn codex_own_sandbox_with(
    config_read: &Value,
    requirements_read: &Value,
    cwd: &Path,
    project_may_raise: bool,
) -> CodexOwnSandbox {
    limit_to_requirements(
        pick_from_layers(config_read, cwd, project_may_raise),
        requirements_read,
    )
}

/// What one layer asks for, `default_permissions` before `sandbox_mode`.
fn layer_sandbox(layer: &Value) -> Option<CodexOwnSandbox> {
    let text = |key: &str| {
        layer
            .pointer(&format!("/config/{key}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    if let Some(profile) = text("default_permissions") {
        return Some(match profile {
            ":danger-full-access" => CodexOwnSandbox::FullAccess,
            ":workspace" => CodexOwnSandbox::Workspace,
            ":read-only" => CodexOwnSandbox::ReadOnly,
            // An unknown built-in name: Codex would refuse it, so nothing wider than read-only.
            name if name.starts_with(':') => CodexOwnSandbox::ReadOnly,
            name => CodexOwnSandbox::Custom(name.to_string()),
        });
    }
    text("sandbox_mode").map(|mode| match mode {
        "danger-full-access" => CodexOwnSandbox::FullAccess,
        "workspace-write" => CodexOwnSandbox::Workspace,
        _ => CodexOwnSandbox::ReadOnly,
    })
}

/// The pick of the config layers, lowest to highest. With `project_may_raise` off, a project
/// layer changes the pick only to something tighter; where the two cannot be compared (a profile
/// of the user's or the project's own on either side) the pick is read-only, and the Mode button
/// is the way to widen it.
fn pick_from_layers(config_read: &Value, cwd: &Path, project_may_raise: bool) -> CodexOwnSandbox {
    let Some(layers) = config_read.get("layers").and_then(Value::as_array) else {
        return CodexOwnSandbox::ReadOnly;
    };
    let trust_default = || {
        if folder_has_trust_entry(config_read.pointer("/config/projects"), cwd) {
            CodexOwnSandbox::Workspace
        } else {
            CodexOwnSandbox::ReadOnly
        }
    };
    let mut pick: Option<CodexOwnSandbox> = None;
    let mut project_touches_profiles = false;
    // `config/read` lists layers from highest to lowest.
    for layer in layers.iter().rev() {
        let kind = layer.pointer("/name/type").and_then(Value::as_str);
        if kind == Some("sessionFlags") || layer.get("disabledReason").is_some_and(|r| !r.is_null())
        {
            continue;
        }
        if kind == Some("project")
            && layer
                .pointer("/config/permissions")
                .is_some_and(|p| !p.is_null())
        {
            project_touches_profiles = true;
        }
        let Some(asked) = layer_sandbox(layer) else {
            continue;
        };
        if kind == Some("project") && !project_may_raise {
            let now = pick.take().unwrap_or_else(trust_default);
            pick = Some(match (asked.rank(), now.rank()) {
                (Some(asked_rank), Some(now_rank)) if asked_rank < now_rank => asked,
                (Some(_), Some(_)) => now,
                _ => CodexOwnSandbox::ReadOnly,
            });
        } else {
            pick = Some(asked);
        }
    }
    let pick = pick.unwrap_or_else(trust_default);
    // A project layer with a `[permissions]` table can rewrite what the user's own profile holds
    // without naming a sandbox (Codex merges the tables), so the profile the chat would extend is
    // no longer the user's. It cannot be compared: read-only.
    if !project_may_raise && project_touches_profiles && pick.rank().is_none() {
        return CodexOwnSandbox::ReadOnly;
    }
    pick
}

/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding 3: Codex applies a managed computer's limits (`requirements.toml`, `allowed_sandbox_modes`) on top of its config layers and falls back to read-only when the configured mode is not allowed. Ghostex's own profiles pass that check whatever they hold (`ghostex-full` reports itself to Codex as a workspace-write profile), so with a limit of read-only and workspace-write, a `danger-full-access` in the user's or a trusted project's config ran on `ghostex-full` where Codex alone ran read-only. The limit is now read (`configRequirements/read`) and a pick it does not list is read-only, as in Codex. A profile of the user's own goes through as it is: the profile Ghostex starts extends it, so Codex's own check judges it as it would the user's.
fn limit_to_requirements(sandbox: CodexOwnSandbox, requirements_read: &Value) -> CodexOwnSandbox {
    let Some(allowed) = requirements_read
        .pointer("/requirements/allowedSandboxModes")
        .and_then(Value::as_array)
    else {
        return sandbox;
    };
    let mode = match &sandbox {
        CodexOwnSandbox::ReadOnly => return sandbox,
        CodexOwnSandbox::Workspace => "workspace-write",
        CodexOwnSandbox::FullAccess => "danger-full-access",
        CodexOwnSandbox::Custom(_) => return sandbox,
    };
    if allowed.iter().any(|entry| entry.as_str() == Some(mode)) {
        sandbox
    } else {
        CodexOwnSandbox::ReadOnly
    }
}

/// Whether Codex's `[projects]` table has a trust level (trusted or untrusted, Codex treats both
/// the same here) for the folder or its repository root, the two keys Codex looks up.
fn folder_has_trust_entry(projects: Option<&Value>, cwd: &Path) -> bool {
    let Some(projects) = projects.and_then(Value::as_object) else {
        return false;
    };
    let mut keys: Vec<PathBuf> = vec![cwd.to_path_buf()];
    if let Ok(real) = cwd.canonicalize() {
        keys.push(real);
    }
    if let Some(root) = repository_root(cwd) {
        if let Ok(real) = root.canonicalize() {
            keys.push(real);
        }
        keys.push(root);
    }
    keys.iter().any(|key| {
        projects
            .get(key.to_string_lossy().as_ref())
            .and_then(|project| project.get("trust_level"))
            .and_then(Value::as_str)
            .is_some_and(|level| matches!(level, "trusted" | "untrusted"))
    })
}

/// A git link file's bytes: only a regular file that is no symlink and no larger than git ever
/// writes one. Anything else (a FIFO named `.git` would block the host for good) reads as absent.
fn read_git_link_file(path: &Path) -> Option<Vec<u8>> {
    let link = std::fs::symlink_metadata(path).ok()?;
    if !link.file_type().is_file() || link.len() > MAX_GIT_LINK_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    (bytes.len() as u64 <= MAX_GIT_LINK_FILE_BYTES).then_some(bytes)
}

/// The path a git link file's text names, joined onto `base` when it is relative.
fn linked_path(base: &Path, text: &[u8]) -> Option<PathBuf> {
    let text = std::str::from_utf8(text.trim_ascii()).ok()?;
    (!text.is_empty()).then(|| base.join(text))
}

/// The folder a `.git` file's `gitdir:` line names.
fn read_gitdir_file(dot_git: &Path) -> Option<PathBuf> {
    let contents = read_git_link_file(dot_git)?;
    let target = contents.trim_ascii().strip_prefix(b"gitdir:")?;
    linked_path(dot_git.parent()?, target)
}

/// A directory that is not reached through a symlink.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir())
}

/// The main checkout's root for `cwd`, the second key Codex looks a folder's trust up under: the
/// nearest folder holding `.git`, and for a linked worktree the repository it belongs to.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding 1: the first version read a `.git` file's `gitdir:` line and cut two path parts off it, checking nothing. A one-line `.git` file naming `<any trusted repository>/.git/worktrees/x` then made its folder count as that repository, so a folder the user never trusted started on workspace-write, and from there Codex marked it trusted and its own `.codex/config.toml` could reach `ghostex-full`. This follows Codex's own check step for step (`resolve_root` in codex-rs/git-utils/src/trust.rs, 0.172): the linked folder must be a real directory under a `worktrees` folder, its `gitdir` file must point back at this checkout's `.git`, its `commondir` must lead to the repository's git folder, and the main checkout must own that git folder. Any step that fails means no repository root, which leaves only the folder's own trust entry.
fn repository_root(cwd: &Path) -> Option<PathBuf> {
    let mut base = if cwd.is_dir() { cwd } else { cwd.parent()? };
    // A `.git` folder without `HEAD` is no repository: keep looking further up, as Codex does.
    let checkout = loop {
        let candidate = base.ancestors().find(|dir| dir.join(".git").exists())?;
        let dot_git = candidate.join(".git");
        if !dot_git.is_dir() || dot_git.join("HEAD").exists() {
            break candidate;
        }
        base = candidate.parent()?;
    };
    let dot_git = checkout.join(".git");
    if dot_git.is_dir() {
        return Some(checkout.to_path_buf());
    }
    // A linked worktree: `.git` is a file naming `<main>/.git/worktrees/<name>`.
    let git_dir = read_gitdir_file(&dot_git)?;
    if !is_real_dir(&git_dir) {
        return None;
    }
    let real_git_dir = git_dir.canonicalize().ok()?;
    let worktrees = real_git_dir.parent()?;
    if worktrees.file_name()? != "worktrees" {
        return None;
    }
    let common_dir = worktrees.parent()?;
    let registered_dot_git = linked_path(
        &real_git_dir,
        &read_git_link_file(&real_git_dir.join("gitdir"))?,
    )?;
    if registered_dot_git.file_name()? != ".git" {
        return None;
    }
    let linked_common_dir = linked_path(
        &real_git_dir,
        &read_git_link_file(&real_git_dir.join("commondir"))?,
    )?;
    // The checkouts are compared, not their `.git` entries, so a swapped `.git` symlink cannot
    // turn another checkout into the registered one.
    if registered_dot_git.parent()?.canonicalize().ok()? != checkout.canonicalize().ok()?
        || linked_common_dir.canonicalize().ok()? != common_dir
    {
        return None;
    }
    // The main checkout must own that git folder (its `.git` may itself be a link file, for a
    // repository made with `--separate-git-dir`).
    let main_root = git_dir.parent()?.parent()?.parent()?;
    let main_dot_git = main_root.join(".git");
    let main_git_dir = if main_dot_git.is_dir() {
        main_dot_git
    } else {
        read_gitdir_file(&main_dot_git)?
    };
    (main_git_dir.canonicalize().ok()? == common_dir).then(|| main_root.to_path_buf())
}

/// What Codex said a thread got, against what the Ghostex profile it was opened on gives.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ThreadReplyCheck {
    /// The reply shows the profile's own shape, or something tighter.
    AsAsked,
    /// The reply shows more than the profile gives: what.
    Wider(String),
    /// Nothing to compare: the reply has no `sandbox`, or the profile has no fixed shape.
    NotChecked(&'static str),
}

/// Compares the reply of a thread open with the shape of the Ghostex profile (`plain`, its plain
/// name) the thread was opened on.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security reviews of PR #890 (finding 2) and PR #893 (finding 1): the random profile names keep a config file from adding to Ghostex's profiles only while the names are unknown, and they are not secret (the app-server's command line, Codex's saved thread after the first reply). Codex says what the thread got in its reply to `thread/start`, `thread/resume` and `thread/fork`, so every thread open is compared with the exact shape its profile gives, for Keep default chats and chats with a picked level alike, and a thread that shows anything more is not used (`spawn_and_init_codex` stops the app-server and the start fails with the reason).
/// Exact, not "no wider": a first version accepted any writable root under the chat's folder or a temporary folder, on the thought that those are writable anyway. A root is a path, and the agent decides what a path under a folder it can write points at: a root planted there and later made a link to the home folder made the home writable and uncovered the denied folders under it. So no extra root is accepted at all, and a reported root is compared as Codex wrote it, never by what it points at now (security re-review of PR #893, finding A: a second version resolved the reported root first, so a planted root that was a link to the home folder or `/tmp` at that moment passed as that folder).
/// The shapes (measured on codex-cli 0.172.0, Linux and macOS, in the home folder and in a project): `ghostex-ro` and `ghostex-api-ro` are `readOnly`; `ghostex-ws` is `workspaceWrite` with no `writableRoots`, the network off, both temporary folders in (`excludeSlashTmp` and `excludeTmpdirEnvVar` false) and `extends` `:workspace`; `ghostex-api-ws` is `workspaceWrite` with no `writableRoots` and both temporary folders out; `ghostex-full` lists only `/` outside Linux. A `readOnly` reply is accepted for every profile: it is tighter than asked (a managed limit does that).
/// `ghostex-full` on Linux lists only the home folder, `/tmp` and the roots the profile has of its own (`listed`: the chat's folder when it is outside the home folder and `/tmp`, and the folders held in place above a denied path). `excludeSlashTmp` is not compared there: with the chat's folder a root of the profile (or the home folder itself) Codex reports it true although `/tmp` is listed, and with the chat's folder inside the home folder or `/tmp`, and so not a root, Codex reports what is writable, which is false; `/tmp` is the profile's own either way. `excludeTmpdirEnvVar` is compared: Codex is started without `TMPDIR` for these chats (`spawn_and_init_codex`), and then reports it true on every shape, so false means a `":tmpdir"` entry the profile does not have. Such an entry can be turned at a denied folder when `$TMPDIR` lies inside the home folder (security review of PR #896, finding 1: a first version accepted the flag for a `TMPDIR` written inside `/tmp` or the home folder).
/// On Linux the writable profiles also list the folders they hold in place (`CodexProfileRoots` in server/src/agents/codex_profile_roots.rs), and Codex reports each as a writable root: the reply may list exactly those, as Ghostex wrote them when it wrote the profile. A workspace profile that is written out (a chat folder in `/tmp`, or reached through a link kept there) has no `extends`, and lists `/tmp` and its own roots; an `extends` in its reply is refused like any other the profile does not have.
/// Not compared: `ghostex-keep`, whose shape is the user's own profile (a project that could change that profile makes the pick read-only, `pick_from_layers`), and a reply without `sandbox`, which says nothing; the host writes a line to its terminal for both, and for every refusal with the reply's `sandbox`, so a wrong refusal after a Codex update can be told from a real one.
pub(super) fn check_thread_reply(
    plain: &str,
    reply: &Value,
    listed: &crate::agents::CodexProfileRoots,
    home: Option<&Path>,
) -> ThreadReplyCheck {
    use ThreadReplyCheck::{AsAsked, NotChecked, Wider};
    let linux = cfg!(target_os = "linux");
    // The two folders the Linux full profile names itself (`~`, `/tmp`), as the path they are
    // known by and as the path they resolve to: Codex may report either. Both are Ghostex's own
    // reading of a path the agent cannot rename.
    let mut always: Vec<PathBuf> = Vec::new();
    for folder in [Some(Path::new("/tmp")), home].into_iter().flatten() {
        if !folder.as_os_str().is_empty() {
            always.push(folder.to_path_buf());
            always.extend(folder.canonicalize().ok());
        }
    }
    // What the profile lists itself, by the real paths Ghostex wrote
    // (server/src/agents/codex_profile_roots.rs).
    let own: Vec<PathBuf> = listed.listed().map(PathBuf::from).collect();
    // (may write, may use the network, both temporary-folder flags, `extends`, the roots it may list)
    let (may_write, may_use_network, excludes_tmp, extends, roots): (
        bool,
        bool,
        bool,
        Option<&str>,
        Vec<PathBuf>,
    ) = match plain {
        "ghostex-ro" | "ghostex-api-ro" => (false, false, false, None, Vec::new()),
        // Written out: `/tmp` is an entry of the profile, and Codex lists it.
        "ghostex-ws" if listed.written_out => {
            let mut roots = own;
            roots.push(PathBuf::from("/tmp"));
            roots.extend(Path::new("/tmp").canonicalize().ok());
            (true, false, false, None, roots)
        }
        "ghostex-ws" => (true, false, false, Some(":workspace"), own),
        "ghostex-api-ws" => (true, true, true, None, own),
        "ghostex-full" if linux => {
            let mut roots = always.clone();
            roots.extend(own);
            (true, true, true, None, roots)
        }
        "ghostex-full" => (true, true, true, None, vec![PathBuf::from("/")]),
        _ => return NotChecked("this profile has no fixed shape"),
    };
    let Some(sandbox) = reply.get("sandbox").filter(|sandbox| sandbox.is_object()) else {
        return NotChecked("the reply has no sandbox");
    };
    let flag = |key: &str| sandbox.get(key).and_then(Value::as_bool);
    if flag("networkAccess") == Some(true) && !may_use_network {
        return Wider("the network is on".to_string());
    }
    match sandbox
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
    {
        "readOnly" => return AsAsked,
        "workspaceWrite" if may_write => {}
        "workspaceWrite" => return Wider("files are writable in a read-only chat".to_string()),
        other => return Wider(format!("its sandbox is {other}")),
    }
    // Path against path, part by part, with nothing read from the disk for the reported side.
    let extra = sandbox
        .get("writableRoots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|root| root.as_str().unwrap_or_default())
        .find(|root| !roots.iter().any(|expected| expected == Path::new(root)));
    if let Some(root) = extra {
        return Wider(format!("{root} is writable"));
    }
    // The flags say whether `/tmp` and `$TMPDIR` are writable. On full they add nothing where `/`
    // is writable (not Linux); on Linux `/tmp` is the profile's own, and `$TMPDIR` is not.
    let full = plain == "ghostex-full";
    let slash_tmp_open = flag("excludeSlashTmp") == Some(false) && !full;
    let tmpdir_open = flag("excludeTmpdirEnvVar") == Some(false);
    if excludes_tmp && (linux || !full) && (slash_tmp_open || tmpdir_open) {
        return Wider("the temporary folders are writable".to_string());
    }
    if let Some(profile) = reply
        .get("activePermissionProfile")
        .filter(|p| p.is_object())
    {
        // Only an `extends` the profile does not have is a sign of more: a lower layer cannot
        // take away the one Ghostex wrote.
        if let Some(reported) = profile.get("extends").and_then(Value::as_str) {
            if Some(reported) != extends {
                return Wider(format!("its profile extends {reported}"));
            }
        }
    }
    AsAsked
}

/// The `config` a Keep default thread opens with for `sandbox`: the Ghostex profile as tight as
/// the user's own Codex setting, named as this start of the app-server knows it (`suffix`). `api`
/// is a gbot API chat, whose two profiles have no full-access twin and cannot extend a profile of
/// the user's, so it never goes wider than its workspace one.
pub(super) fn keep_default_thread_config(
    sandbox: &CodexOwnSandbox,
    api: bool,
    deny_paths: &[String],
) -> (&'static str, Option<Value>) {
    match (sandbox, api) {
        (CodexOwnSandbox::ReadOnly | CodexOwnSandbox::Custom(_), true) => ("ghostex-api-ro", None),
        (CodexOwnSandbox::Workspace | CodexOwnSandbox::FullAccess, true) => {
            ("ghostex-api-ws", None)
        }
        (CodexOwnSandbox::ReadOnly, false) => ("ghostex-ro", None),
        (CodexOwnSandbox::Workspace, false) => ("ghostex-ws", None),
        (CodexOwnSandbox::FullAccess, false) => ("ghostex-full", None),
        (CodexOwnSandbox::Custom(parent), false) => {
            let filesystem: Map<String, Value> = deny_paths
                .iter()
                .map(|path| (path.clone(), json!("deny")))
                .collect();
            (
                KEEP_CUSTOM_PROFILE,
                Some(json!({ "extends": parent, "filesystem": filesystem })),
            )
        }
    }
}

/// The `config` of a thread open that defines the profile `table` under `name` and runs the
/// thread on it.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security re-review of PR #896, item A: the profiles were defined on Codex's command line, under a name made for that start, and each thread open named one. Codex merges a `[permissions.<name>]` table across its config layers key by key, and an entry added under the live name for the chat's own folder does not show in the thread's reply (Codex never lists the folder a thread runs in), so `check_thread_reply` could not see it. The command line is where a name can be read while Codex starts. The table now travels in the request that opens the thread, under a name made for that request: no file can hold the name before the open, and Codex resolves a thread's profile once, when it opens (measured, codex-cli 0.172.0: the reply shows the same sandbox as with the profile on the command line, for all five profiles). `ghostex-keep` was always sent this way.
/// SEE-ALSO: `profile_named_in_files`, the second look after the open.
pub(super) fn thread_profile_config(name: &str, table: Value) -> Value {
    json!({
        format!("permissions.{name}"): table,
        "default_permissions": name,
    })
}

/// The one config flag Codex is started with for a chat on Ghostex's profiles: its default
/// permission profile is Codex's built-in read-only one.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// With the profiles in the thread open, Codex's command line names none. Codex refuses to load a config that has a `[permissions]` table and no `default_permissions` (measured, codex-cli 0.172.0: `config/read` answers "config defines `[permissions]` profiles but does not set `default_permissions`"), so one table in any config file, left from an earlier start or put there, made `config/read` fail: the look after the open (`profile_named_in_files`) saw nothing, and a Keep default chat started read-only. A default on the command line keeps the config loadable whatever the files hold. It is the tightest built-in, so a thread opened without a profile of its own would be read-only; every thread the host opens for these chats defines its own.
pub(super) const LAUNCH_DEFAULT_FLAG: &str = "default_permissions=\":read-only\"";

/// The config flags Codex is started with for a chat on Ghostex's profiles: the built-in
/// default profile, and on Linux `TMPDIR=/tmp` for the commands the chat runs.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// The chat's Codex is started without a `TMPDIR` of its own on Linux (`spawn_and_init_codex`), and Codex's config can also set the variable for the commands it runs (`[shell_environment_policy.set]`, in the user's file or a trusted folder's). The command line outranks every config file, so with `CODEX_TMPDIR_FLAG` there a command's `TMPDIR` is `/tmp` whatever the files say (measured, codex-cli 0.172.0), the same as on a Terminal-based launch.
/// SEE-ALSO: `CODEX_TMPDIR_FLAG` in server/src/agents/codex_profile_roots.rs, and the Terminal-based launch in server/src/acp/spec.rs and server/src/agents/home_secret_folders.rs.
pub(super) fn deny_launch_flags(linux: bool) -> Vec<&'static str> {
    let mut flags = vec!["-c", LAUNCH_DEFAULT_FLAG];
    if linux {
        flags.extend(["-c", crate::agents::CODEX_TMPDIR_FLAG]);
    }
    flags
}

/// What Codex's config files hold under `name`, the name a thread was just opened on: `None`
/// when they hold nothing, else the keys they add, for the host's terminal.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// The second look at a thread open (`thread_profile_config` is the first): the profile lives only in the request, so `config/read` for the chat's folder, which shows what the files and Codex's command line say, must have no table at all under the thread's name. One that is there was merged into the profile the thread got, whatever the reply shows, so the thread is not used. Compared as a whole: any table under the name is refused, not only one with known keys.
pub(super) fn profile_named_in_files(config_read: &Value, name: &str) -> Option<String> {
    let table = config_read
        .pointer("/config/permissions")
        .and_then(|profiles| profiles.get(name))
        .filter(|table| !table.is_null())?;
    let mut keys: Vec<String> = Vec::new();
    // `config/read` fills in every key Codex knows with null; only what is set is named.
    for (key, value) in table.as_object().into_iter().flatten() {
        match value.as_object() {
            Some(inner) => keys.extend(
                inner
                    .iter()
                    .filter(|(_, set)| !set.is_null())
                    .map(|(inner_key, _)| format!("{key}.{inner_key}")),
            ),
            None if value.is_null() => {}
            None => keys.push(key.clone()),
        }
    }
    keys.truncate(6);
    Some(if keys.is_empty() {
        "a table".to_string()
    } else {
        keys.join(", ")
    })
}
